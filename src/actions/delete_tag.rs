use std::sync::Arc;

use laravel::db::{self, col, values};
use laravel::model::update;

use crate::enums::TagChildren;
use crate::error::TagsError;
use crate::events::TagDeleted;
use crate::keys::TagId;
use crate::models::Tag;
use crate::support::{path, soft_delete, store, tree_lock, tx};
use crate::types::TagTypeRegistry;

/// Deletes a tag (soft), removing its taggings (the PHP `DeleteTagAction`). Its children are
/// refused, moved up to its parent, or deleted with it. Dispatches [`TagDeleted`].
#[derive(Debug, Clone)]
pub struct DeleteTag {
    registry: Arc<TagTypeRegistry>,
}

impl DeleteTag {
    /// The action over `registry`.
    pub const fn new(registry: Arc<TagTypeRegistry>) -> Self {
        Self { registry }
    }

    /// Deletes `tag`; an already deleted tag is returned as it is.
    ///
    /// # Errors
    ///
    /// [`TagsError::NotFound`] when the row is gone, and [`TagsError::HasChildren`] for a tag with
    /// children and [`TagChildren::Refuse`].
    // One transaction mirrors the PHP action step by step; splitting it hides the lock order.
    #[allow(clippy::too_many_lines)]
    pub async fn execute(&self, tag: &Tag, children: TagChildren) -> Result<Tag, TagsError> {
        let tag_type = self.registry.resolve(&tag.tag_type)?;
        let tag = tag.clone();
        tx::run(move |nested| {
            let (tag, tag_type) = (tag.clone(), tag_type.clone());
            async move {
                if tag_type.hierarchical {
                    tree_lock::lock(&tag.tag_type, &tag.scope_key).await?;
                    let mut keys = vec![tag.id];
                    if let Some(known) = Tag::query().filter(Tag::id.eq(tag.id)).first().await? {
                        keys.extend(known.parent_id);
                        keys.extend(tree_lock::subtree_keys(&known).await?);
                    }
                    tree_lock::lock_tags(keys).await?;
                }
                let fresh = if tag_type.hierarchical {
                    tree_lock::read(&tag.id, nested).await?
                } else {
                    Tag::query()
                        .filter(Tag::id.eq(tag.id))
                        .lock_for_update()
                        .first()
                        .await?
                }
                .ok_or_else(TagsError::not_found)?;
                if fresh.trashed() {
                    return Ok(fresh);
                }
                let kids = tree_lock::children(&fresh, nested).await?;
                if !kids.is_empty() && children == TagChildren::Refuse {
                    return Err(TagsError::has_children(&fresh.slug_text().unwrap_or_default()));
                }
                let subtree = if children == TagChildren::Delete {
                    tree_lock::descendants(&fresh, nested).await?
                } else {
                    Vec::new()
                };
                let mut ids: Vec<TagId> = vec![fresh.id];
                ids.extend(subtree.iter().map(|tag| tag.id));
                let mut lock_keys = ids.clone();
                lock_keys.extend(kids.iter().map(|kid| kid.id));
                let locked = Tag::query()
                    .filter(Tag::live())
                    .filter(Tag::id.is_in(lock_keys))
                    .order_by(Tag::id)
                    .lock_for_update()
                    .get()
                    .await?;
                if children == TagChildren::Reparent {
                    let parent = match &fresh.parent_id {
                        Some(key) => tree_lock::read_live(key, nested).await?,
                        None => None,
                    };
                    for mut kid in kids {
                        let old_prefix = path::subtree_prefix(&kid);
                        let old_depth = kid.depth;
                        let position =
                            store::position(&kid.tag_type, &kid.scope_key, parent.as_ref(), None, Some(&kid)).await?;
                        let (parent_id, under, depth) = (
                            parent.as_ref().map(|parent| parent.id),
                            path::under(parent.as_ref()),
                            path::depth_under(parent.as_ref()),
                        );
                        update!(kid {
                            parent_id: parent_id,
                            path: under,
                            depth: depth,
                            position: position,
                        })
                        .await?;
                        // The kid's own shift: `-1` under a live grandparent, more when that one
                        // is trashed and the kid becomes a root.
                        store::rewrite_subtree(&kid, &old_prefix, kid.depth - old_depth, nested).await?;
                    }
                }
                let wanted: std::collections::HashSet<&TagId> = ids.iter().collect();
                let mut deleted: Vec<Tag> = locked.into_iter().filter(|row| wanted.contains(&row.id)).collect();
                for row in &mut deleted {
                    soft_delete(row).await?;
                }
                let detached = db::table("taggables")
                    .filter(col("tag_id").is_in(ids.clone()))
                    .delete()
                    .await?;
                db::table("tags")
                    .filter(col("id").is_in(ids))
                    .update(values! { usage_count: 0_i64 })
                    .await?;
                for row in &mut deleted {
                    row.usage_count = 0;
                }
                let mut result = deleted.iter().find(|row| row.id == fresh.id).cloned().unwrap_or(fresh);
                result.usage_count = 0;
                let subtree: Vec<Tag> = deleted.into_iter().filter(|row| row.id != result.id).collect();
                TagDeleted {
                    tag: result.clone(),
                    detached,
                    subtree,
                }
                .dispatch()
                .await?;
                Ok(result)
            }
        })
        .await
    }
}
