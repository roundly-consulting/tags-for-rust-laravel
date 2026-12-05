use std::sync::Arc;

use package_toolkit_for_rust_laravel::reference::ModelRef;

use crate::data::{StoredTag, TagData};
use crate::error::TagsError;
use crate::events::{TagCreated, TagRestored};
use crate::models::Tag;
use crate::names;
use crate::support::drafts::TagDraft;
use crate::support::{lookup, scope_key, store, tx};
use crate::types::TagTypeRegistry;

/// Finds a tag by name, in the scope then globally, or creates it there (the PHP
/// `FindOrCreateTagAction`). A deleted holder of the slug is restored as it was.
#[derive(Debug, Clone)]
pub struct FindOrCreateTag {
    registry: Arc<TagTypeRegistry>,
}

impl FindOrCreateTag {
    /// The action over `registry`.
    pub const fn new(registry: Arc<TagTypeRegistry>) -> Self {
        Self { registry }
    }

    /// Finds or creates the tag `data` names.
    ///
    /// # Errors
    ///
    /// Invalid input, or a slug held by another tag.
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
        let tag_type = self.registry.resolve(tag_type)?;
        let draft = TagDraft::from_data(tag_type.clone(), &data, scope, false)?;
        let lookup_name = names::lookup_name(&draft.name);
        let keys = if draft.scope_key == scope_key::GLOBAL {
            vec![scope_key::GLOBAL.to_owned()]
        } else {
            vec![draft.scope_key.clone(), scope_key::GLOBAL.to_owned()]
        };
        let inputs = [lookup_name.clone()];
        if let Some((_, found)) = lookup::by_strings(&tag_type, &keys, &inputs, false).await?.pop() {
            return Ok(StoredTag::found(found));
        }
        tx::run(move |nested| {
            let (draft, tag_type, keys, inputs) = (draft.clone(), tag_type.clone(), keys.clone(), inputs.clone());
            async move {
                let draft = draft.under_lock(nested).await?;
                if let Some((_, found)) = lookup::by_strings(&tag_type, &keys, &inputs, false).await?.pop() {
                    return Ok(StoredTag::found(found));
                }
                let stored = store::store(&draft, Some(&inputs[0]), true, nested).await?;
                if stored.created {
                    TagCreated {
                        tag: stored.tag.clone(),
                    }
                    .dispatch()
                    .await?;
                } else if stored.restored {
                    TagRestored {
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
