//! Resolving a tag selection (the PHP twin's `ResolveTagsAction`): models, keys and names to tags
//! per type, with the names no tag holds yet.

use std::sync::Arc;

use translatable_for_rust_laravel::Translations;

use crate::data::{TagInput, TagSelection};
use crate::error::TagsError;
use crate::hosts::TaggableRef;
use crate::keys::{self, TagId};
use crate::models::Tag;
use crate::names;
use crate::support::{lookup, scope_key, taggings};
use crate::types::{TagType, TagTypeRegistry};

/// A resolved selection.
#[derive(Debug, Clone, Default)]
pub(crate) struct Resolved {
    /// The types involved, in first-seen order.
    pub types: Vec<Arc<TagType>>,
    /// The tags per type, unique by key, in input order.
    pub tags: Vec<(String, Vec<Tag>)>,
    /// The names no tag holds yet, per type: slug in the current locale to the name map.
    pub missing: Vec<(String, Vec<(String, Translations)>)>,
}

impl Resolved {
    fn add_type(&mut self, tag_type: Arc<TagType>) -> Arc<TagType> {
        if let Some(found) = self.types.iter().find(|seen| seen.name == tag_type.name) {
            return found.clone();
        }
        self.types.push(tag_type.clone());
        tag_type
    }

    fn add_tag(&mut self, name: &str, tag: Tag) {
        let group = if let Some(index) = self.tags.iter().position(|(seen, _)| seen == name) {
            &mut self.tags[index].1
        } else {
            self.tags.push((name.to_owned(), Vec::new()));
            let last = self.tags.len() - 1;
            &mut self.tags[last].1
        };
        match group.iter_mut().find(|seen| seen.id == tag.id) {
            Some(seen) => *seen = tag,
            None => group.push(tag),
        }
    }

    /// Every resolved tag, type by type.
    pub(crate) fn all_tags(&self) -> impl Iterator<Item = &Tag> {
        self.tags.iter().flat_map(|(_, tags)| tags.iter())
    }

    /// The tags of type `name`.
    pub(crate) fn tags_of(&self, name: &str) -> Vec<Tag> {
        self.tags
            .iter()
            .find(|(seen, _)| seen == name)
            .map_or_default(|(_, tags)| tags.clone())
    }

    /// The missing names of type `name`.
    pub(crate) fn missing_of(&self, name: &str) -> Vec<(String, Translations)> {
        self.missing
            .iter()
            .find(|(seen, _)| seen == name)
            .map_or_default(|(_, names)| names.clone())
    }
}

/// The type plain strings in `selection` resolve to, when it names any (the PHP `typeOfNames`).
pub(crate) fn type_of_names(
    selection: &TagSelection,
    tag_type: Option<&str>,
    registry: &TagTypeRegistry,
) -> Result<Option<Arc<TagType>>, TagsError> {
    let names = selection
        .tags
        .iter()
        .any(|input| matches!(input.clone().normalized(), TagInput::Name(_)));
    if !names {
        return Ok(None);
    }
    match tag_type {
        Some(name) => registry.resolve(name).map(Some),
        None => registry.default_type(),
    }
}

/// Resolves `selection` for `taggable`. `strict` refuses unknown keys, foreign scopes, deleted
/// tags, disallowed types and (for curated types) unknown names; otherwise they are skipped.
pub(crate) async fn resolve(
    registry: &TagTypeRegistry,
    taggable: &TaggableRef,
    selection: &TagSelection,
    tag_type: Option<&str>,
    strict: bool,
) -> Result<Resolved, TagsError> {
    let explicit = tag_type.map(|name| registry.resolve(name)).transpose()?;
    let mut resolved = Resolved::default();
    let mut models: Vec<Tag> = Vec::new();
    let mut keys: Vec<String> = Vec::new();
    let mut strings: Vec<String> = Vec::new();
    for input in &selection.tags {
        match input.clone().normalized() {
            TagInput::Tag(tag) => models.push(*tag),
            TagInput::Key(key) => keys.push(key.0),
            TagInput::Name(name) => strings.push(name),
        }
    }
    models.extend(load_keys(&keys, strict).await?);
    for tag in models {
        if !visible_scope_keys(registry, taggable, &tag)?.contains(&tag.scope_key) {
            if strict {
                return Err(TagsError::scope_mismatch(&tag.slug_text().unwrap_or_default()));
            }
            continue;
        }
        if tag.trashed() {
            if strict {
                return Err(TagsError::trashed());
            }
            continue;
        }
        if let Some(explicit) = &explicit
            && tag.tag_type != explicit.name
        {
            return Err(TagsError::type_mismatch(&explicit.name, &tag.tag_type));
        }
        let found = match resolved.types.iter().find(|seen| seen.name == tag.tag_type) {
            Some(found) => found.clone(),
            None => resolved.add_type(registry.resolve(&tag.tag_type)?),
        };
        resolved.add_tag(&found.name, tag);
    }
    let mut string_type = None;
    if !strings.is_empty() {
        let found = match &explicit {
            Some(explicit) => explicit.clone(),
            None => registry.default_type()?.ok_or_else(TagsError::type_required)?,
        };
        string_type = Some(resolved.add_type(found));
    }
    if strict {
        for found in &resolved.types {
            if !found.allows(taggable) {
                return Err(TagsError::type_not_allowed(&found.name, &taggable.model));
            }
        }
    }
    if let Some(string_type) = string_type {
        let (found, missing) = resolve_strings(taggable, &string_type, &strings, strict).await?;
        for tag in found {
            resolved.add_tag(&string_type.name, tag);
        }
        if !missing.is_empty() {
            resolved.missing.push((string_type.name.clone(), missing));
        }
    }
    Ok(resolved)
}

fn visible_scope_keys(registry: &TagTypeRegistry, taggable: &TaggableRef, tag: &Tag) -> Result<Vec<String>, TagsError> {
    match registry.find(&tag.tag_type).ok().flatten() {
        Some(found) => taggings::candidate_scope_keys(taggable, &found),
        None => scope_key::readable(taggable.scope.as_ref(), true),
    }
}

/// The tags `keys` name, trashed included, in input order.
pub(crate) async fn load_keys(keys: &[String], strict: bool) -> Result<Vec<Tag>, TagsError> {
    if keys.is_empty() {
        return Ok(Vec::new());
    }
    let valid: Vec<TagId> = keys.iter().filter_map(|key| keys::parse(key)).collect();
    let found = if valid.is_empty() {
        Vec::new()
    } else {
        Tag::query().filter(Tag::id.is_in(valid)).get().await?
    };
    let mut loaded = Vec::new();
    for key in keys {
        let tag = keys::parse(key).and_then(|id| found.iter().find(|tag| tag.id == id));
        match tag {
            Some(tag) => loaded.push(tag.clone()),
            None if strict => return Err(TagsError::UnknownTagKey(key.clone())),
            None => {}
        }
    }
    Ok(loaded)
}

async fn resolve_strings(
    taggable: &TaggableRef,
    tag_type: &TagType,
    strings: &[String],
    strict: bool,
) -> Result<(Vec<Tag>, Vec<(String, Translations)>), TagsError> {
    let mut usable = Vec::new();
    for string in strings {
        if strict {
            names::normalize(string)?;
        }
        if names::normalize_or_none(string).is_some() {
            usable.push(string.clone());
        }
    }
    let scope_keys = taggings::candidate_scope_keys(taggable, tag_type)?;
    if !strict {
        let all = lookup::all_by_strings(tag_type, Some(&scope_keys), &usable).await?;
        return Ok((all.into_iter().flat_map(|(_, tags)| tags).collect(), Vec::new()));
    }
    let found = lookup::by_strings(tag_type, &scope_keys, &usable, false).await?;
    let mut missing: Vec<(String, Translations)> = Vec::new();
    for string in &usable {
        if found.iter().any(|(input, _)| input == string) {
            continue;
        }
        if tag_type.curated {
            return Err(TagsError::not_found_name(
                &names::normalize_or_none(string).unwrap_or_default(),
                &tag_type.name,
            ));
        }
        let map = names::name_map(&crate::data::Localized::Text(string.clone()))?;
        let slug = names::slugify(&names::lookup_name(&map), &names::current_locale());
        match missing.iter_mut().find(|(seen, _)| *seen == slug) {
            Some(entry) => entry.1 = map,
            None => missing.push((slug, map)),
        }
    }
    Ok((found.into_iter().map(|(_, tag)| tag).collect(), missing))
}
