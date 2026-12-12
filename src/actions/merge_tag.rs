use std::collections::HashSet;
use std::sync::Arc;

use laravel::db::{self, col, values};
use laravel::model::update;

use crate::data::TagMerge;
use crate::enums::TagChildren;
use crate::error::TagsError;
use crate::events::TagMerged;
use crate::models::Tag;
use crate::support::{path, soft_delete, store, taggings, tree_lock, tx};
use crate::types::TagTypeRegistry;

/// How many keys one statement names.
const CHUNK: usize = 1000;

/// Merges one tag into another of the same type (the PHP `MergeTagAction`): its taggings move
/// over (a record carrying both keeps one), its children are refused, moved under the survivor or
/// deleted, and it is deleted. Safe under concurrency: the tree, both tags and every tagged
/// record are locked in a fixed order. Dispatches [`TagMerged`].
#[derive(Debug, Clone)]
pub struct MergeTag {
    registry: Arc<TagTypeRegistry>,
}

/// The records tagged with `tag` (morph and key), unique, optionally locked.
async fn tagged(tag: &Tag, locked: bool) -> Result<Vec<(String, crate::keys::HostKey)>, TagsError> {
    #[derive(db::FromRow)]
    struct Row {
        taggable_type: String,
        taggable_id: crate::keys::HostKey,
    }
    let query = db::table("taggables")
        .select(["taggable_type", "taggable_id"])
        .filter(col("tag_id").eq(tag.id));
    let query = if locked { query.lock_for_update() } else { query };
    let rows: Vec<Row> = query.get().await?;
    // Hashed: a popular tag has tens of thousands of taggings, checked while rows are locked.
    let mut seen = HashSet::with_capacity(rows.len());
    let mut records: Vec<(String, crate::keys::HostKey)> = Vec::with_capacity(rows.len());
    for row in rows {
        let record = (row.taggable_type, row.taggable_id);
        if seen.insert(record.clone()) {
            records.push(record);
        }
    }
    Ok(records)
}

fn live(tag: Option<Tag>) -> Result<Tag, TagsError> {
    match tag {
        None => Err(TagsError::not_found()),
        Some(tag) if tag.trashed() => Err(TagsError::trashed()),
        Some(tag) => Ok(tag),
    }
}

impl MergeTag {
    /// The action over `registry`.
    pub const fn new(registry: Arc<TagTypeRegistry>) -> Self {
        Self { registry }
    }

    /// Merges `from` into `into`.
    ///
    /// # Errors
    ///
    /// The same tag, another type, a deleted tag, a merge into a descendant, children refused
    /// or unable to move, or a too deep tree.
    // One transaction mirrors the PHP action step by step; splitting it hides the lock order.
    #[allow(clippy::too_many_lines)]
    pub async fn execute(&self, from: &Tag, into: &Tag, children: TagChildren) -> Result<TagMerge, TagsError> {
        if from.key_text() == into.key_text() {
            return Err(TagsError::merge("messages.merge.same_tag"));
        }
        if from.tag_type != into.tag_type {
            return Err(TagsError::type_mismatch(&from.tag_type, &into.tag_type));
        }
        let tag_type = self.registry.resolve(&from.tag_type)?;
        let (from, into) = (from.clone(), into.clone());
        tx::run(move |nested| {
            let (from, into, tag_type) = (from.clone(), into.clone(), tag_type.clone());
            async move {
                if tag_type.hierarchical {
                    tree_lock::lock(&from.tag_type, &from.scope_key).await?;
                }
                let first = tagged(&from, false).await?;
                taggings::lock_taggables(&first).await?;
                let mut keys = vec![from.id, into.id];
                if tag_type.hierarchical
                    && let Some(known) = Tag::query().filter(Tag::id.eq(from.id)).first().await?
                {
                    keys.extend(tree_lock::subtree_keys(&known).await?);
                }
                tree_lock::lock_tags(keys).await?;
                let rows = Tag::query()
                    .filter(Tag::id.is_in(vec![from.id, into.id]))
                    .lock_for_update()
                    .get()
                    .await?;
                let mut source = live(rows.iter().find(|row| row.id == from.id).cloned())?;
                let mut target = live(rows.iter().find(|row| row.id == into.id).cloned())?;
                if tag_type.hierarchical && path::is_within(&target, &source) {
                    return Err(TagsError::merge("messages.merge.into_descendant"));
                }
                let kids = if tag_type.hierarchical {
                    tree_lock::children(&source, nested).await?
                } else {
                    Vec::new()
                };
                if !kids.is_empty() && children != TagChildren::Delete {
                    if children == TagChildren::Refuse {
                        return Err(TagsError::has_children_merge(&source.slug_text().unwrap_or_default()));
                    }
                    if source.scope_key != target.scope_key {
                        return Err(TagsError::merge("messages.merge.children_across_scopes"));
                    }
                    if let Some(max) = tag_type.max_depth {
                        let deepest = tree_lock::deepest_below(&source, nested).await?.unwrap_or(source.depth);
                        if deepest + target.depth - source.depth > max {
                            return Err(TagsError::too_deep(max));
                        }
                    }
                }
                let moving = tagged(&source, true).await?;
                let first: HashSet<&(String, crate::keys::HostKey)> = first.iter().collect();
                let rest: Vec<(String, crate::keys::HostKey)> = moving
                    .iter()
                    .filter(|record| !first.contains(record))
                    .cloned()
                    .collect();
                taggings::lock_taggables(&rest).await?;
                let carried = tagged(&target, true).await?;
                let carried_set: HashSet<&(String, crate::keys::HostKey)> = carried.iter().collect();
                let duplicates: Vec<&(String, crate::keys::HostKey)> =
                    moving.iter().filter(|record| carried_set.contains(record)).collect();
                let mut deduplicated = 0;
                let mut morphs: Vec<&str> = Vec::new();
                for (morph, _) in &duplicates {
                    if !morphs.contains(&morph.as_str()) {
                        morphs.push(morph);
                    }
                }
                for morph in morphs {
                    let keys: Vec<crate::keys::HostKey> = duplicates
                        .iter()
                        .filter(|(seen, _)| seen == morph)
                        .map(|(_, key)| *key)
                        .collect();
                    for chunk in keys.chunks(CHUNK) {
                        deduplicated += db::table("taggables")
                            .filter(col("tag_id").eq(source.id))
                            .filter(col("taggable_type").eq(morph))
                            .filter(col("taggable_id").is_in(chunk.to_vec()))
                            .delete()
                            .await?;
                    }
                }
                let moved = db::table("taggables")
                    .filter(col("tag_id").eq(source.id))
                    .update(values! { tag_id: target.id })
                    .await?;
                let usage = i64::try_from(carried.len()).unwrap_or(i64::MAX) + i64::try_from(moved).unwrap_or(i64::MAX);
                db::table("tags")
                    .filter(col("id").eq(target.id))
                    .update(values! { usage_count: usage })
                    .await?;
                target.usage_count = usage;
                let mut reparented = Vec::new();
                let mut deleted = Vec::new();
                if !kids.is_empty() && children == TagChildren::Reparent {
                    for mut kid in kids.clone() {
                        let old_prefix = path::subtree_prefix(&kid);
                        let old_depth = kid.depth;
                        let position =
                            store::position(&kid.tag_type, &kid.scope_key, Some(&target), None, Some(&kid)).await?;
                        let (parent_id, under, depth) = (
                            Some(target.id),
                            path::under(Some(&target)),
                            path::depth_under(Some(&target)),
                        );
                        update!(kid {
                            parent_id: parent_id,
                            path: under,
                            depth: depth,
                            position: position,
                        })
                        .await?;
                        store::rewrite_subtree(&kid, &old_prefix, kid.depth - old_depth, nested).await?;
                        reparented.push(kid);
                    }
                }
                if !kids.is_empty() && children == TagChildren::Delete {
                    deleted = tree_lock::descendants(&source, nested).await?;
                    let keys: Vec<_> = deleted.iter().map(|tag| tag.id).collect();
                    for descendant in &mut deleted {
                        soft_delete(descendant).await?;
                        descendant.usage_count = 0;
                    }
                    db::table("taggables")
                        .filter(col("tag_id").is_in(keys.clone()))
                        .delete()
                        .await?;
                    db::table("tags")
                        .filter(col("id").is_in(keys))
                        .update(values! { usage_count: 0_i64 })
                        .await?;
                }
                soft_delete(&mut source).await?;
                db::table("tags")
                    .filter(col("id").eq(source.id))
                    .update(values! { usage_count: 0_i64 })
                    .await?;
                source.usage_count = 0;
                TagMerged {
                    from: source.clone(),
                    into: target.clone(),
                    moved,
                    deduplicated,
                    reparented,
                    deleted,
                }
                .dispatch()
                .await?;
                Ok(TagMerge {
                    into: target,
                    moved,
                    deduplicated,
                    from: source,
                })
            }
        })
        .await
    }
}
