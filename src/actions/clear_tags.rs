use std::sync::Arc;

use crate::data::TagChanges;
use crate::error::TagsError;
use crate::hosts::TaggableRef;
use crate::keys::TagId;
use crate::support::{taggings, tx};
use crate::types::TagTypeRegistry;

/// Removes a record's tags, of one type or all (the PHP `ClearTagsAction`).
#[derive(Debug, Clone)]
pub struct ClearTags {
    registry: Arc<TagTypeRegistry>,
}

impl ClearTags {
    /// The action over `registry`.
    pub const fn new(registry: Arc<TagTypeRegistry>) -> Self {
        Self { registry }
    }

    /// Clears `taggable`'s tags of `tag_type` (`None`: every type).
    ///
    /// # Errors
    ///
    /// An unknown type or an unsaved record.
    pub async fn execute(&self, taggable: &TaggableRef, tag_type: Option<&str>) -> Result<TagChanges, TagsError> {
        let name = tag_type
            .map(|name| self.registry.resolve(name))
            .transpose()?
            .map(|found| found.name.clone());
        let taggable = taggable.clone();
        tx::run(move |nested| {
            let (taggable, name) = (taggable.clone(), name.clone());
            async move {
                taggings::lock(&taggable).await?;
                let current = taggings::current_for_write(&taggable, name.as_deref(), Vec::new(), true, nested).await?;
                let detach: Vec<TagId> = current.keys().copied().collect();
                taggings::apply(&taggable, &[], &detach, &[]).await
            }
        })
        .await
    }
}
