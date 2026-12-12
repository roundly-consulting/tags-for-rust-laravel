//! Taggings (the PHP twin's `Taggings` and `ApplyTagChangesAction`): which tags a record carries,
//! the locks a tagging write takes, and the write itself with its usage counts and events.

use std::collections::BTreeMap;

use laravel::db::{self, col, values};
use package_toolkit_for_rust_laravel::reference::ModelRef;

use crate::data::{StoredTag, TagChanges};
use crate::error::TagsError;
use crate::events::{Tagged, Untagged};
use crate::hosts::TaggableRef;
use crate::keys::TagId;
use crate::models::Tag;
use crate::support::{now, scope_key, tree_lock};
use crate::types::TagType;

/// The scope a record's new tags of `tag_type` belong to (`None` for a global-only type).
pub(crate) fn creation_scope<'a>(taggable: &'a TaggableRef, tag_type: &TagType) -> Option<&'a ModelRef> {
    if tag_type.global_only {
        None
    } else {
        taggable.scope.as_ref()
    }
}

/// The scope keys a record sees tags of `tag_type` in: its scope's, then global.
pub(crate) fn candidate_scope_keys(taggable: &TaggableRef, tag_type: &TagType) -> Result<Vec<String>, TagsError> {
    scope_key::readable(creation_scope(taggable, tag_type), true)
}

/// Locks the tree new tags of `tag_type` go into, when tagging by name may create one there (a
/// free-form hierarchical type).
pub(crate) async fn lock_tree_for_names(taggable: &TaggableRef, tag_type: Option<&TagType>) -> Result<(), TagsError> {
    if let Some(tag_type) = tag_type
        && tag_type.hierarchical
        && !tag_type.curated
    {
        let key = scope_key::of(creation_scope(taggable, tag_type))?;
        tree_lock::lock(&tag_type.name, &key).await?;
    }
    Ok(())
}

/// Locks the record's own row, so tagging writes to one record queue up.
pub(crate) async fn lock(taggable: &TaggableRef) -> Result<(), TagsError> {
    let found = db::table(taggable.table.as_str())
        .filter(col(taggable.key_column.as_str()).eq(taggable.id))
        .lock_for_update()
        .exists()
        .await?;
    if found {
        Ok(())
    } else {
        Err(TagsError::unsaved(&taggable.model))
    }
}

/// A live tag key condition (`tag_id IN (SELECT id FROM tags WHERE deleted_at IS NULL)`).
fn live_tags() -> db::Condition {
    col("tag_id").is_in(db::table("tags").select(["id"]).filter(col("deleted_at").is_null()))
}

/// The record's taggings: tag key to type, of live tags unless `include_deleted_tags`.
pub(crate) async fn current(
    taggable: &TaggableRef,
    tag_type: Option<&str>,
    locked: bool,
    include_deleted_tags: bool,
) -> Result<BTreeMap<TagId, String>, TagsError> {
    #[derive(db::FromRow)]
    struct Row {
        tag_id: TagId,
        #[db(rename = "type")]
        tag_type: String,
    }
    let query = db::table("taggables")
        .select(["tag_id", "type"])
        .filter(col("taggable_type").eq(taggable.morph()))
        .filter(col("taggable_id").eq(taggable.id))
        .filter((!include_deleted_tags).then(live_tags))
        .filter(tag_type.map(|name| col("type").eq(name)));
    let query = if locked { query.lock_for_update() } else { query };
    let rows: Vec<Row> = query.get().await?;
    Ok(rows.into_iter().map(|row| (row.tag_id, row.tag_type)).collect())
}

/// The record's taggings for a write, with the tag rows locked (the PHP `currentForWrite`).
pub(crate) async fn current_for_write(
    taggable: &TaggableRef,
    tag_type: Option<&str>,
    also_lock: Vec<TagId>,
    lock_current: bool,
    nested: bool,
) -> Result<BTreeMap<TagId, String>, TagsError> {
    let snapshot = current(taggable, tag_type, false, false).await?;
    if !nested {
        let mut keys: Vec<TagId> = if lock_current {
            snapshot.keys().copied().collect()
        } else {
            Vec::new()
        };
        keys.extend(also_lock);
        tree_lock::lock_tags(keys).await?;
        return Ok(snapshot);
    }
    let mut keys: Vec<TagId> = snapshot.keys().copied().collect();
    keys.extend(also_lock);
    let locked = tree_lock::lock_tags(keys).await?;
    let current = current(taggable, tag_type, true, false).await?;
    let rest: Vec<TagId> = current.keys().filter(|key| !locked.contains(key)).copied().collect();
    tree_lock::lock_tags(rest).await?;
    Ok(current)
}

/// Locks host rows by morph name and key, morphs sorted, keys sorted, in chunks (the PHP
/// `lockTaggables`). Morph names that name no registered model are skipped.
pub(crate) async fn lock_taggables(records: &[(String, crate::keys::HostKey)]) -> Result<(), TagsError> {
    let hosts = crate::tags().await?.registry().hosts();
    let mut by_type: BTreeMap<&str, Vec<crate::keys::HostKey>> = BTreeMap::new();
    for (morph, key) in records {
        by_type.entry(morph.as_str()).or_default().push(*key);
    }
    for (morph, mut keys) in by_type {
        let Some(model) = hosts.taggable_by_morph(morph).or_else(|| hosts.scope_by_morph(morph)) else {
            continue;
        };
        keys.sort_unstable();
        keys.dedup();
        for chunk in keys.chunks(1000) {
            db::table(model.table.as_str())
                .select([model.key.as_str()])
                .filter(col(model.key.as_str()).is_in(chunk.to_vec()))
                .order_by(model.key.as_str())
                .lock_for_update()
                .pluck::<crate::keys::HostKey>(model.key.as_str())
                .await?;
        }
    }
    Ok(())
}

/// Removes every tagging of `tag` and zeroes its count (the PHP `Taggings::purge`).
pub(crate) async fn purge(tag: &mut Tag) -> Result<u64, TagsError> {
    let removed = db::table("taggables").filter(col("tag_id").eq(tag.id)).delete().await?;
    if tag.usage_count != 0 {
        db::table("tags")
            .filter(col("id").eq(tag.id))
            .update(values! { usage_count: 0_i64 })
            .await?;
        tag.usage_count = 0;
    }
    Ok(removed)
}

/// Adds one use to `increment` and takes one from `decrement` (never below zero).
pub(crate) async fn adjust_counts(increment: &[TagId], decrement: &[TagId]) -> Result<(), TagsError> {
    if !increment.is_empty() {
        db::table("tags")
            .filter(col("id").is_in(increment.to_vec()))
            .increment("usage_count", 1)
            .await?;
    }
    if !decrement.is_empty() {
        db::table("tags")
            .filter(col("id").is_in(decrement.to_vec()))
            .filter(col("usage_count").gt(0))
            .decrement("usage_count", 1)
            .await?;
    }
    Ok(())
}

/// Attaches `attach` and detaches `detach` (the PHP `ApplyTagChangesAction`): the rows are
/// locked, attached tags must be live, only still-carried tags detach, counts follow and
/// `Tagged` / `Untagged` go out after commit.
pub(crate) async fn apply(
    taggable: &TaggableRef,
    attach: &[TagId],
    detach: &[TagId],
    stored: &[StoredTag],
) -> Result<TagChanges, TagsError> {
    let mut keys: Vec<TagId> = attach.iter().chain(detach).copied().collect();
    keys.sort_unstable();
    keys.dedup();
    if keys.is_empty() {
        return Ok(TagChanges::none(taggable.clone()));
    }
    let rows = Tag::query()
        .filter(Tag::id.is_in(keys))
        .order_by(Tag::id)
        .lock_for_update()
        .get()
        .await?;
    let find = |key: &TagId| rows.iter().find(|row| row.id == *key).cloned();
    let mut attached = Vec::new();
    for key in attach {
        match find(key) {
            Some(tag) if !tag.trashed() => attached.push(tag),
            _ => return Err(TagsError::trashed()),
        }
    }
    let candidates: Vec<Tag> = detach.iter().filter_map(find).collect();
    let mut detached = still_attached(taggable, candidates).await?;
    if !attached.is_empty() {
        let stamp = now();
        let rows: Vec<_> = attached
            .iter()
            .map(|tag| {
                values! {
                    tag_id: tag.id,
                    taggable_type: taggable.morph(),
                    taggable_id: taggable.id,
                    type: tag.tag_type.as_str(),
                    created_at: stamp,
                }
            })
            .collect();
        db::table("taggables").insert(rows).await?;
    }
    if !detached.is_empty() {
        db::table("taggables")
            .filter(col("taggable_type").eq(taggable.morph()))
            .filter(col("taggable_id").eq(taggable.id))
            .filter(col("tag_id").is_in(detached.iter().map(|tag| tag.id).collect::<Vec<_>>()))
            .delete()
            .await?;
    }
    let increment: Vec<TagId> = attached.iter().map(|tag| tag.id).collect();
    let decrement: Vec<TagId> = detached.iter().map(|tag| tag.id).collect();
    adjust_counts(&increment, &decrement).await?;
    for tag in &mut attached {
        tag.usage_count += 1;
    }
    for tag in &mut detached {
        tag.usage_count = (tag.usage_count - 1).max(0);
    }
    if !attached.is_empty() {
        Tagged {
            taggable: taggable.reference.clone(),
            tags: attached.clone(),
        }
        .dispatch()
        .await?;
    }
    if !detached.is_empty() {
        Untagged {
            taggable: taggable.reference.clone(),
            tags: detached.clone(),
        }
        .dispatch()
        .await?;
    }
    let matching = |created: bool| -> Vec<Tag> {
        attached
            .iter()
            .filter(|tag| {
                stored
                    .iter()
                    .any(|result| result.tag.id == tag.id && if created { result.created } else { result.restored })
            })
            .cloned()
            .collect()
    };
    let created = matching(true);
    let restored = matching(false);
    Ok(TagChanges {
        taggable: taggable.clone(),
        attached,
        detached,
        created,
        restored,
    })
}

/// The tags of `tags` the record still carries (locked).
async fn still_attached(taggable: &TaggableRef, tags: Vec<Tag>) -> Result<Vec<Tag>, TagsError> {
    if tags.is_empty() {
        return Ok(tags);
    }
    let carried: Vec<TagId> = db::table("taggables")
        .select(["tag_id"])
        .filter(col("taggable_type").eq(taggable.morph()))
        .filter(col("taggable_id").eq(taggable.id))
        .filter(col("tag_id").is_in(tags.iter().map(|tag| tag.id).collect::<Vec<_>>()))
        .lock_for_update()
        .pluck("tag_id")
        .await?;
    let carried: std::collections::HashSet<TagId> = carried.into_iter().collect();
    Ok(tags.into_iter().filter(|tag| carried.contains(&tag.id)).collect())
}
