//! Storing a draft (the PHP twin's `TagStore`): find the slug holders, restore a deleted one,
//! or insert a new tag in a savepoint, mapping a lost race to the winner or a duplicate error.

use laravel::db::{self, col};
use laravel::model::{create, update};
use translatable_for_rust_laravel::Translations;

use crate::data::StoredTag;
use crate::error::TagsError;
use crate::keys::TagId;
use crate::models::Tag;
use crate::names::MAX_POSITION;
use crate::support::drafts::TagDraft;
use crate::support::{lookup, path, slugs, taggings, tree_lock, tx};
use crate::types::TagType;

/// Stores `draft`. With a `lookup` name, an existing live tag of that name is returned instead.
pub(crate) async fn store(
    draft: &TagDraft,
    lookup_name: Option<&str>,
    locked: bool,
    nested: bool,
) -> Result<StoredTag, TagsError> {
    if draft.tag_type.hierarchical && !locked {
        lock_all(std::slice::from_ref(draft)).await?;
    }
    let claimed = slugs::claimed(&draft.name, &draft.slug);
    let holders = lookup::holders(&draft.tag_type.name, &draft.scope_key, &claimed, None, true).await?;
    let scope_keys = [draft.scope_key.clone()];
    if let Some(name) = lookup_name
        && let Some(existing) = lookup::match_in(&holders, &scope_keys, name)
    {
        return Ok(StoredTag::found(existing));
    }
    if let Some(live) = holders.iter().find(|tag| !tag.trashed()) {
        return Err(duplicate(live, &claimed, false));
    }
    let mut trashed: Vec<&Tag> = Vec::new();
    for holder in &holders {
        if !trashed.iter().any(|seen| seen.id == holder.id) {
            trashed.push(holder);
        }
    }
    if let Some(second) = trashed.get(1) {
        return Err(duplicate(second, &claimed, true));
    }
    if let Some(found) = trashed.first() {
        let tag = (*found).clone();
        let filled = draft.replaces.then(|| fill_attributes(&tag, draft));
        let parent = if draft.placed {
            Placement::To(draft.parent.clone().map(Box::new))
        } else {
            Placement::Keep
        };
        let position = if draft.replaces { draft.position } else { None };
        let tag = restore(
            tag,
            &draft.tag_type,
            parent,
            position,
            draft.orphan_as_root,
            nested,
            filled,
        )
        .await?;
        return Ok(StoredTag {
            tag,
            created: false,
            restored: true,
        });
    }
    let parent = draft.parent.as_ref();
    if let (Some(parent), Some(max)) = (parent, draft.tag_type.max_depth)
        && path::depth_under(Some(parent)) > max
    {
        return Err(TagsError::too_deep(max));
    }
    let position = position(&draft.tag_type.name, &draft.scope_key, parent, draft.position, None).await?;
    let (scope_type, scope_id) = match &draft.scope {
        Some(scope) => {
            let (kind, id) = crate::support::scope_key::columns(scope)?;
            (Some(kind), Some(id))
        }
        None => (None, None),
    };
    let insert = create!(Tag {
        tag_type: draft.tag_type.name.clone(),
        scope_type: scope_type,
        scope_id: scope_id,
        scope_key: draft.scope_key.clone(),
        parent_id: parent.map(|parent| parent.id),
        path: path::under(parent),
        depth: path::depth_under(parent),
        position: position,
        name: draft.name.clone(),
        description: Some(draft.description.clone()),
        slug: Some(draft.slug.clone()),
        color: draft.color.clone(),
        icon: draft.icon.clone(),
        usage_count: 0_i64,
    });
    match tx::savepoint(async move { Ok(insert.await?) }).await {
        Ok(tag) => Ok(StoredTag {
            tag,
            created: true,
            restored: false,
        }),
        Err(error) if tx::is_unique_violation(&error) => {
            let winners = lookup::holders(&draft.tag_type.name, &draft.scope_key, &claimed, None, true).await?;
            if let Some(name) = lookup_name
                && let Some(existing) = lookup::match_in(&winners, &scope_keys, name)
            {
                return Ok(StoredTag::found(existing));
            }
            Err(winners.first().map_or_else(TagsError::duplicate_generic, |winner| {
                duplicate(winner, &claimed, winner.trashed())
            }))
        }
        Err(error) => Err(error),
    }
}

/// Locks the trees of `drafts` (sorted by type and scope key) and the rows they will touch (the
/// PHP `lockAll`).
pub(crate) async fn lock_all(drafts: &[TagDraft]) -> Result<(), TagsError> {
    let mut trees: Vec<(String, &TagDraft)> = Vec::new();
    for draft in drafts {
        if draft.tag_type.hierarchical || draft.parent.is_some() || draft.position.is_some() {
            let key = format!("{}\0{}", draft.tag_type.name, draft.scope_key);
            match trees.iter_mut().find(|(seen, _)| *seen == key) {
                Some(entry) => entry.1 = draft,
                None => trees.push((key, draft)),
            }
        }
    }
    trees.sort_by(|a, b| a.0.as_bytes().cmp(b.0.as_bytes()));
    for (_, draft) in &trees {
        tree_lock::lock(&draft.tag_type.name, &draft.scope_key).await?;
    }
    tree_lock::lock_tags(rows_for(drafts).await?).await?;
    Ok(())
}

/// The tag rows a store of `drafts` reads or writes (the PHP `rowsFor`).
pub(crate) async fn rows_for(drafts: &[TagDraft]) -> Result<Vec<TagId>, TagsError> {
    let mut keys: Vec<TagId> = Vec::new();
    for draft in drafts {
        let claimed = slugs::claimed(&draft.name, &draft.slug);
        let holders = lookup::holders(&draft.tag_type.name, &draft.scope_key, &claimed, None, false).await?;
        let holder = holders.iter().find(|tag| tag.trashed());
        keys.extend(holders.iter().map(|tag| tag.id));
        keys.extend(draft.parent.as_ref().map(|parent| parent.id));
        if let Some(holder) = holder
            && draft.tag_type.hierarchical
        {
            keys.extend(holder.parent_id);
            keys.extend(
                Tag::query()
                    .filter(tree_lock::descendants_of(holder))
                    .pluck(Tag::id)
                    .await?,
            );
        }
        if let Some(position) = draft.position {
            let under = match holder {
                Some(holder) if !draft.placed => holder.parent_id,
                _ => draft.parent.as_ref().map(|parent| parent.id),
            };
            let siblings = Tag::query()
                .filter(Tag::live())
                .filter(Tag::tag_type.eq(draft.tag_type.name.clone()))
                .filter(Tag::scope_key.eq(draft.scope_key.clone()))
                .filter(Tag::position.ge(position))
                .filter(match under {
                    Some(parent) => Tag::parent_id.eq(Some(parent)),
                    None => Tag::parent_id.is_null(),
                })
                .pluck(Tag::id)
                .await?;
            keys.extend(siblings);
        }
    }
    Ok(keys)
}

/// Where a restore puts the tag.
#[derive(Debug, Clone)]
pub(crate) enum Placement {
    /// Back under its old parent (a root when that parent is gone and `orphan_as_root`).
    Keep,
    /// Under this parent (`None`: a root).
    To(Option<Box<Tag>>),
}

/// Restores the deleted `tag` (the PHP `TagStore::restore`): placed, positioned, its stale
/// taggings purged and its subtree's paths rewritten.
pub(crate) async fn restore(
    mut tag: Tag,
    tag_type: &TagType,
    placement: Placement,
    position: Option<i64>,
    orphan_as_root: bool,
    nested: bool,
    filled: Option<Filled>,
) -> Result<Tag, TagsError> {
    let old_prefix = path::subtree_prefix(&tag);
    let old_depth = tag.depth;
    let old_parent = tag.parent_text();
    let parent = match placement {
        Placement::Keep => match &tag.parent_id {
            None => None,
            Some(key) => match tree_lock::read(key, nested).await? {
                Some(parent) if !parent.trashed() => Some(parent),
                _ if orphan_as_root => None,
                _ => return Err(TagsError::hierarchy("messages.hierarchy.parent_trashed")),
            },
        },
        Placement::To(parent) => {
            if let Some(parent) = &parent
                && path::is_within(parent, &tag)
            {
                return Err(TagsError::hierarchy("messages.hierarchy.cycle"));
            }
            parent.map(|parent| *parent)
        }
    };
    if let Some(max) = tag_type.max_depth {
        let height = tree_lock::deepest_below(&tag, nested)
            .await?
            .map_or(0, |deepest| deepest - old_depth);
        if path::depth_under(parent.as_ref()) + height > max {
            return Err(TagsError::too_deep(max));
        }
    }
    let new_parent = parent.as_ref().map(Tag::key_text);
    let position = if position.is_some() || new_parent != old_parent {
        self::position(&tag.tag_type, &tag.scope_key, parent.as_ref(), position, Some(&tag)).await?
    } else {
        tag.position
    };
    taggings::purge(&mut tag).await?;
    let filled = filled.unwrap_or_else(|| Filled::of(&tag));
    let parent_id = parent.as_ref().map(|parent| parent.id);
    let under = path::under(parent.as_ref());
    let depth = path::depth_under(parent.as_ref());
    let deleted_at: Option<laravel::time::Timestamp> = None;
    update!(tag {
        parent_id: parent_id,
        path: under,
        depth: depth,
        position: position,
        name: filled.name,
        description: filled.description,
        slug: filled.slug,
        color: filled.color,
        icon: filled.icon,
        deleted_at: deleted_at,
    })
    .await?;
    rewrite_subtree(&tag, &old_prefix, tag.depth - old_depth, nested).await?;
    Ok(tag)
}

/// The position a tag takes among its live siblings: last, or `position` with the later ones
/// shifted down (the PHP `TagStore::position`).
pub(crate) async fn position(
    tag_type: &str,
    scope_key: &str,
    parent: Option<&Tag>,
    position: Option<i64>,
    except: Option<&Tag>,
) -> Result<i64, TagsError> {
    let siblings = || {
        Tag::query()
            .filter(Tag::live())
            .filter(Tag::tag_type.eq(tag_type.to_owned()))
            .filter(Tag::scope_key.eq(scope_key.to_owned()))
            .filter(match parent {
                Some(parent) => Tag::parent_id.eq(Some(parent.id)),
                None => Tag::parent_id.is_null(),
            })
            .filter(except.map(|tag| !Tag::id.eq(tag.id)))
    };
    let Some(position) = position else {
        let max: Option<i64> = siblings().max(Tag::position).await?;
        if max.is_some_and(|max| max >= MAX_POSITION) {
            return Err(TagsError::invalid_position());
        }
        return Ok(max.map_or(0, |max| max + 1));
    };
    if siblings().filter(Tag::position.ge(MAX_POSITION)).exists().await? {
        return Err(TagsError::invalid_position());
    }
    siblings()
        .filter(Tag::position.ge(position))
        .increment(Tag::position, 1)
        .await?;
    Ok(position)
}

/// Rewrites the paths and depths below `tag` after it moved (the PHP
/// `RewriteSubtreePathsAction`), in chunks of 200; returns how many rows changed.
pub(crate) async fn rewrite_subtree(
    tag: &Tag,
    old_prefix: &str,
    depth_delta: i64,
    nested: bool,
) -> Result<u64, TagsError> {
    let new_prefix = path::subtree_prefix(tag);
    if new_prefix == old_prefix && depth_delta == 0 {
        return Ok(0);
    }
    let mut rewritten = 0;
    let mut after: Option<TagId> = None;
    loop {
        let query = Tag::query()
            .filter(Tag::tag_type.eq(tag.tag_type.clone()))
            .filter(Tag::scope_key.eq(tag.scope_key.clone()))
            .filter(col("tags.path").starts_with(old_prefix))
            .filter(after.map(|key| Tag::id.gt(key)))
            .order_by(Tag::id)
            .limit(200);
        let query = if nested { query.lock_for_update() } else { query };
        let page = query.get().await?;
        crate::keys::advanced(after, &page)?;
        let Some(last) = page.last() else {
            break;
        };
        after = Some(last.id);
        for descendant in &page {
            let suffix = descendant.path.get(old_prefix.len()..).unwrap_or_default();
            db::table("tags")
                .filter(col("id").eq(descendant.id))
                .update(db::values! {
                    path: format!("{new_prefix}{suffix}"),
                    depth: descendant.depth + depth_delta,
                })
                .await?;
            rewritten += 1;
        }
    }
    Ok(rewritten)
}

/// The attributes a write gives a tag.
#[derive(Debug, Clone)]
pub(crate) struct Filled {
    pub name: Translations,
    pub description: Option<Translations>,
    pub slug: Option<Translations>,
    pub color: Option<String>,
    pub icon: Option<String>,
}

impl Filled {
    /// The attributes `tag` already has.
    pub(crate) fn of(tag: &Tag) -> Self {
        Self {
            name: tag.name.clone(),
            description: tag.description.clone(),
            slug: tag.slug.clone(),
            color: tag.color.clone(),
            icon: tag.icon.clone(),
        }
    }
}

/// A draft's colour, icon, names, description and slugs for `tag` (the PHP `fillAttributes`):
/// slugs of locales the new name keeps survive, manual ones win, and the slug rule fills the
/// rest.
pub(crate) fn fill_attributes(tag: &Tag, draft: &TagDraft) -> Filled {
    let mut next = tag.clone();
    next.name = draft.name.clone();
    let mut kept = Translations::new();
    for (locale, slug) in tag.slugs().iter() {
        if draft.name.get(locale).is_some() {
            let _ = kept.set(locale, Some(slug));
        }
    }
    next.slug = Some(kept);
    slugs::follow(&mut next, &tag.name, &draft.slug, draft.tag_type.stable_slugs);
    Filled {
        name: next.name,
        description: Some(draft.description.clone()),
        slug: next.slug,
        color: draft.color.clone(),
        icon: draft.icon.clone(),
    }
}

/// The duplicate error naming the first slug `holder` holds.
fn duplicate(holder: &Tag, claimed: &[(String, String)], trashed: bool) -> TagsError {
    for (locale, slug) in claimed {
        if holder.slug_for(locale) == Some(slug.as_str()) {
            return if trashed {
                TagsError::duplicate_trashed(slug, locale)
            } else {
                TagsError::duplicate(slug, Some(locale))
            };
        }
    }
    TagsError::duplicate_generic()
}
