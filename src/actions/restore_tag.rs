use std::sync::Arc;

use crate::error::TagsError;
use crate::events::TagRestored;
use crate::models::Tag;
use crate::support::store::{self, Placement};
use crate::support::{tree_lock, tx};
use crate::types::TagTypeRegistry;

/// Restores a deleted tag under its old parent (the PHP `RestoreTagAction`). A live tag is
/// returned as it is.
#[derive(Debug, Clone)]
pub struct RestoreTag {
    registry: Arc<TagTypeRegistry>,
}

impl RestoreTag {
    /// The action over `registry`.
    pub const fn new(registry: Arc<TagTypeRegistry>) -> Self {
        Self { registry }
    }

    /// Restores `tag`.
    ///
    /// # Errors
    ///
    /// [`TagsError::NotFound`] when the row is gone, or a tree rule (a deleted parent).
    pub async fn execute(&self, tag: &Tag) -> Result<Tag, TagsError> {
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
                let fresh = Tag::query()
                    .filter(Tag::id.eq(tag.id))
                    .lock_for_update()
                    .first()
                    .await?
                    .ok_or_else(TagsError::not_found)?;
                if !fresh.trashed() {
                    return Ok(fresh);
                }
                let restored = store::restore(fresh, &tag_type, Placement::Keep, None, false, nested, None).await?;
                TagRestored { tag: restored.clone() }.dispatch().await?;
                Ok(restored)
            }
        })
        .await
    }
}
