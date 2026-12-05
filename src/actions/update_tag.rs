use std::sync::Arc;

use laravel::model::update;
use translatable_for_rust_laravel::Translations;

use crate::data::UpdateTagData;
use crate::error::TagsError;
use crate::events::TagUpdated;
use crate::models::Tag;
use crate::names;
use crate::support::{lookup, slugs, tree_lock, tx};
use crate::types::TagTypeRegistry;

/// Changes a tag's names, description, slugs, colour or icon (the PHP `UpdateTagAction`). Names
/// and slugs merge over the current ones per locale; a renamed locale takes a new slug unless the
/// type keeps stable slugs. Dispatches [`TagUpdated`] when anything changed.
#[derive(Debug, Clone)]
pub struct UpdateTag {
    registry: Arc<TagTypeRegistry>,
}

/// The entries of a map, in order.
fn entries(map: &Translations) -> Vec<(String, String)> {
    map.iter()
        .map(|(locale, value)| (locale.to_owned(), value.to_owned()))
        .collect()
}

/// `base` with `over` merged on top, PHP-array style (existing locales keep their place).
fn merged(base: &Translations, over: &Translations) -> Translations {
    let mut map = base.clone();
    for (locale, value) in over.iter() {
        let _ = map.set(locale, Some(value));
    }
    map
}

impl UpdateTag {
    /// The action over `registry`.
    pub const fn new(registry: Arc<TagTypeRegistry>) -> Self {
        Self { registry }
    }

    /// Applies `data` to `tag`.
    ///
    /// # Errors
    ///
    /// Invalid input, a deleted tag ([`TagsError::NotFound`]) or a taken slug
    /// ([`TagsError::Duplicate`]).
    // One transaction mirrors the PHP action step by step; splitting it hides the lock order.
    #[allow(clippy::too_many_lines)]
    pub async fn execute(&self, tag: &Tag, data: UpdateTagData) -> Result<Tag, TagsError> {
        let tag_type = self.registry.resolve(&tag.tag_type)?;
        let name = data.name.as_ref().map(names::name_map).transpose()?;
        let description = match &data.description {
            Some(Some(text)) => Some(names::description(Some(text))?),
            _ => None,
        };
        let cleared = match &data.description {
            Some(Some(text)) => names::cleared_locales(Some(text))?,
            _ => Vec::new(),
        };
        let slug = data.slug.as_ref().map(|slug| names::slug(Some(slug))).transpose()?;
        let color = match &data.color {
            Some(color) => Some(names::color(color.as_deref())?),
            None => None,
        };
        let icon = match &data.icon {
            Some(icon) => Some(names::icon(icon.as_deref())?),
            None => None,
        };
        if slug.as_ref().is_some_and(|slug| !slug.is_empty()) && !tag_type.curated {
            return Err(TagsError::invalid_with(
                "messages.invalid.manual_slug_free_form",
                &[("type", &tag_type.name)],
            ));
        }
        let tag = tag.clone();
        tx::run(move |_nested| {
            let (tag, tag_type, data) = (tag.clone(), tag_type.clone(), data.clone());
            let (name, description, cleared, slug, color, icon) = (
                name.clone(),
                description.clone(),
                cleared.clone(),
                slug.clone(),
                color.clone(),
                icon.clone(),
            );
            async move {
                let candidates = slugs::claimed(
                    name.as_ref().unwrap_or(&Translations::new()),
                    slug.as_ref().unwrap_or(&Translations::new()),
                );
                let holders = lookup::holders(&tag_type.name, &tag.scope_key, &candidates, Some(&tag), false).await?;
                let mut keys = vec![tag.id];
                keys.extend(holders.iter().map(|holder| holder.id));
                tree_lock::lock_tags(keys).await?;
                let mut fresh = Tag::query()
                    .filter(Tag::live())
                    .filter(Tag::id.eq(tag.id))
                    .lock_for_update()
                    .first()
                    .await?
                    .ok_or_else(TagsError::trashed)?;
                let mut changed: Vec<String> = Vec::new();
                let mut probe: Vec<(String, String)> = Vec::new();
                let mut next = fresh.clone();
                if let Some(name) = &name {
                    let target = merged(&fresh.name, name);
                    if entries(&target) != entries(&fresh.name) {
                        changed.push("name".to_owned());
                        for (locale, value) in name.iter() {
                            let takes = if tag_type.stable_slugs {
                                fresh.slug_for(locale).is_none()
                            } else {
                                fresh.name.get(locale) != Some(value)
                            };
                            if takes {
                                probe.push((locale.to_owned(), names::slugify(value, locale)));
                            }
                        }
                        next.name = target;
                    }
                }
                let mut manual = Translations::new();
                if let Some(slug) = slug.as_ref().filter(|slug| !slug.is_empty()) {
                    let current = fresh.slugs();
                    let target = merged(&current, slug);
                    if entries(&target) != entries(&current) {
                        changed.push("slug".to_owned());
                        for (locale, value) in slug.iter() {
                            if current.get(locale) != Some(value) {
                                let _ = manual.set(locale, Some(value));
                                match probe.iter_mut().find(|(seen, _)| seen == locale) {
                                    Some(entry) => value.clone_into(&mut entry.1),
                                    None => probe.push((locale.to_owned(), value.to_owned())),
                                }
                            }
                        }
                        next.slug = Some(target);
                    }
                }
                if let Some(given) = &data.description {
                    let target = if given.is_none() {
                        Translations::new()
                    } else {
                        let mut map = merged(
                            &fresh.descriptions(),
                            description.as_ref().unwrap_or(&Translations::new()),
                        );
                        for locale in &cleared {
                            map.remove(locale);
                        }
                        map
                    };
                    if entries(&target) != entries(&fresh.descriptions()) {
                        changed.push("description".to_owned());
                        next.description = Some(target);
                    }
                }
                if let Some(color) = &color
                    && fresh.color != *color
                {
                    changed.push("color".to_owned());
                    next.color.clone_from(color);
                }
                if let Some(icon) = &icon
                    && fresh.icon != *icon
                {
                    changed.push("icon".to_owned());
                    next.icon.clone_from(icon);
                }
                if changed.is_empty() {
                    return Ok(fresh);
                }
                let holders = lookup::holders(&tag_type.name, &fresh.scope_key, &probe, Some(&fresh), true).await?;
                for (locale, value) in &probe {
                    if let Some(holder) = holders
                        .iter()
                        .find(|other| other.slug_for(locale) == Some(value.as_str()))
                    {
                        return Err(if holder.trashed() {
                            TagsError::duplicate_trashed(value, locale)
                        } else {
                            TagsError::duplicate(value, Some(locale))
                        });
                    }
                }
                slugs::follow(&mut next, &fresh.name, &manual, tag_type.stable_slugs);
                let (new_name, new_slug, new_description, new_color, new_icon) =
                    (next.name, next.slug, next.description, next.color, next.icon);
                let saved = tx::savepoint(async {
                    update!(fresh {
                        name: new_name,
                        slug: new_slug,
                        description: new_description,
                        color: new_color,
                        icon: new_icon,
                    })
                    .await?;
                    Ok(fresh)
                })
                .await;
                let fresh = match saved {
                    Ok(fresh) => fresh,
                    Err(error) if tx::is_unique_violation(&error) => return Err(TagsError::duplicate_generic()),
                    Err(error) => return Err(error),
                };
                TagUpdated {
                    tag: fresh.clone(),
                    changed,
                }
                .dispatch()
                .await?;
                Ok(fresh)
            }
        })
        .await
    }
}
