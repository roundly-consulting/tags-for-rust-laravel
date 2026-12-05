use std::sync::Arc;

use laravel::model::update;

use crate::error::TagsError;
use crate::events::TagMoved;
use crate::models::Tag;
use crate::names;
use crate::support::drafts::ensure_parent;
use crate::support::{path, store, tree_lock, tx};
use crate::types::TagTypeRegistry;

/// Moves a tag under another parent (or to the roots) and/or to a position among its siblings
/// (the PHP `MoveTagAction`). Its subtree follows. Dispatches [`TagMoved`] unless nothing moved.
#[derive(Debug, Clone)]
pub struct MoveTag {
    registry: Arc<TagTypeRegistry>,
}

fn same_parent(tag: &Tag, under: Option<&Tag>) -> bool {
    tag.parent_text() == under.map(Tag::key_text)
}

fn closes_its_slot(tag: &Tag, under: Option<&Tag>, position: i64) -> bool {
    same_parent(tag, under) && tag.position < position
}

impl MoveTag {
    /// The action over `registry`.
    pub const fn new(registry: Arc<TagTypeRegistry>) -> Self {
        Self { registry }
    }

    /// Moves `tag` under `under` (`None`: a root), at `position` (`None`: last, or where it is
    /// when the parent doesn't change).
    ///
    /// # Errors
    ///
    /// A flat type, another type or scope, a deleted tag or parent, a cycle or a too deep tree.
    // One transaction mirrors the PHP action step by step; splitting it hides the lock order.
    #[allow(clippy::too_many_lines)]
    pub async fn execute(&self, tag: &Tag, under: Option<&Tag>, position: Option<i64>) -> Result<Tag, TagsError> {
        let tag_type = self.registry.resolve(&tag.tag_type)?;
        let position = names::position(position)?;
        if let Some(under) = under {
            ensure_parent(&tag_type, &tag.scope_key, under)?;
        }
        let (tag, under) = (tag.clone(), under.cloned());
        tx::run(move |nested| {
            let (tag, under, tag_type) = (tag.clone(), under.clone(), tag_type.clone());
            async move {
                tree_lock::lock(&tag.tag_type, &tag.scope_key).await?;
                let known = Tag::query().filter(Tag::id.eq(tag.id)).first().await?;
                let mut keys = vec![tag.id];
                keys.extend(under.as_ref().map(|under| under.id));
                if let Some(known) = &known {
                    keys.extend(known.parent_id);
                    keys.extend(tree_lock::subtree_keys(known).await?);
                }
                if let Some(position) = position {
                    let closing = known
                        .as_ref()
                        .filter(|known| closes_its_slot(known, under.as_ref(), position));
                    let siblings = Tag::query()
                        .filter(Tag::live())
                        .filter(Tag::tag_type.eq(tag.tag_type.clone()))
                        .filter(Tag::scope_key.eq(tag.scope_key.clone()))
                        .filter(match &under {
                            Some(under) => Tag::parent_id.eq(Some(under.id)),
                            None => Tag::parent_id.is_null(),
                        })
                        .filter(!Tag::id.eq(tag.id))
                        .filter(match closing {
                            Some(known) => Tag::position.gt(known.position),
                            None => Tag::position.ge(position),
                        })
                        .pluck(Tag::id)
                        .await?;
                    keys.extend(siblings);
                }
                tree_lock::lock_tags(keys).await?;
                let fresh = tree_lock::read_live(&tag.id, nested)
                    .await?
                    .ok_or_else(TagsError::trashed)?;
                let mut parent = None;
                if let Some(under) = &under {
                    let found = tree_lock::read_live(&under.id, nested)
                        .await?
                        .ok_or_else(|| TagsError::hierarchy("messages.hierarchy.parent_trashed"))?;
                    if path::is_within(&found, &fresh) {
                        return Err(TagsError::hierarchy("messages.hierarchy.cycle"));
                    }
                    parent = Some(found);
                }
                if let Some(max) = tag_type.max_depth {
                    let height = tree_lock::deepest_below(&fresh, nested)
                        .await?
                        .map_or(0, |deepest| deepest - fresh.depth);
                    if path::depth_under(parent.as_ref()) + height > max {
                        return Err(TagsError::too_deep(max));
                    }
                }
                let from = match &fresh.parent_id {
                    Some(key) => tree_lock::read_live(key, nested).await?,
                    None => None,
                };
                let old_prefix = path::subtree_prefix(&fresh);
                let old_depth = fresh.depth;
                if same_parent(&fresh, parent.as_ref()) {
                    let target = match position {
                        Some(position) => position,
                        None => {
                            store::position(&fresh.tag_type, &fresh.scope_key, parent.as_ref(), None, Some(&fresh))
                                .await?
                        }
                    };
                    if target == fresh.position {
                        return Ok(fresh);
                    }
                }
                if let Some(position) = position
                    && closes_its_slot(&fresh, parent.as_ref(), position)
                {
                    Tag::query()
                        .filter(Tag::live())
                        .filter(Tag::tag_type.eq(fresh.tag_type.clone()))
                        .filter(Tag::scope_key.eq(fresh.scope_key.clone()))
                        .filter(match &parent {
                            Some(parent) => Tag::parent_id.eq(Some(parent.id)),
                            None => Tag::parent_id.is_null(),
                        })
                        .filter(!Tag::id.eq(fresh.id))
                        .filter(Tag::position.gt(fresh.position))
                        .decrement(Tag::position, 1)
                        .await?;
                }
                let new_position = store::position(
                    &fresh.tag_type,
                    &fresh.scope_key,
                    parent.as_ref(),
                    position,
                    Some(&fresh),
                )
                .await?;
                let mut fresh = fresh;
                let (parent_id, under_path, depth) = (
                    parent.as_ref().map(|parent| parent.id),
                    path::under(parent.as_ref()),
                    path::depth_under(parent.as_ref()),
                );
                update!(fresh {
                    parent_id: parent_id,
                    path: under_path,
                    depth: depth,
                    position: new_position,
                })
                .await?;
                store::rewrite_subtree(&fresh, &old_prefix, fresh.depth - old_depth, nested).await?;
                TagMoved {
                    tag: fresh.clone(),
                    from,
                    to: parent,
                }
                .dispatch()
                .await?;
                Ok(fresh)
            }
        })
        .await
    }
}
