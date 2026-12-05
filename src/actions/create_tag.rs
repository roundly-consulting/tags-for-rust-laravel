use std::sync::Arc;

use package_toolkit_for_rust_laravel::reference::ModelRef;

use crate::data::{StoredTag, TagData};
use crate::error::TagsError;
use crate::events::{TagCreated, TagRestored};
use crate::models::Tag;
use crate::support::drafts::TagDraft;
use crate::support::{store, tx};
use crate::types::TagTypeRegistry;

/// Creates a tag, or restores the deleted one holding its slug with the new attributes (the PHP
/// `CreateTagAction`). Dispatches [`TagCreated`] or [`TagRestored`].
#[derive(Debug, Clone)]
pub struct CreateTag {
    registry: Arc<TagTypeRegistry>,
}

impl CreateTag {
    /// The action over `registry`.
    pub const fn new(registry: Arc<TagTypeRegistry>) -> Self {
        Self { registry }
    }

    /// Creates a tag of `tag_type` from `data`, global or in `scope`.
    ///
    /// # Errors
    ///
    /// Invalid input, a taken slug ([`TagsError::Duplicate`]) or a tree rule.
    pub async fn execute(&self, tag_type: &str, data: TagData, scope: Option<&ModelRef>) -> Result<Tag, TagsError> {
        Ok(self.execute_stored(tag_type, data, scope).await?.tag)
    }

    /// As [`execute`](Self::execute), saying whether the tag was created or restored.
    pub(crate) async fn execute_stored(
        &self,
        tag_type: &str,
        data: TagData,
        scope: Option<&ModelRef>,
    ) -> Result<StoredTag, TagsError> {
        let draft = TagDraft::from_data(self.registry.resolve(tag_type)?, &data, scope, true)?;
        tx::run(move |nested| {
            let draft = draft.clone();
            async move {
                let draft = draft.under_lock(nested).await?;
                let stored = store::store(&draft, None, true, nested).await?;
                if stored.restored {
                    TagRestored {
                        tag: stored.tag.clone(),
                    }
                    .dispatch()
                    .await?;
                } else {
                    TagCreated {
                        tag: stored.tag.clone(),
                    }
                    .dispatch()
                    .await?;
                }
                Ok(stored)
            }
        })
        .await
    }
}
