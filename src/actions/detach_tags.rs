use std::sync::Arc;

use crate::data::{TagChanges, TagSelection};
use crate::error::TagsError;
use crate::hosts::TaggableRef;
use crate::keys::TagId;
use crate::support::{resolve, taggings, tx};
use crate::types::TagTypeRegistry;

/// Detaches tags from a record (the PHP `DetachTagsAction`). Names match every scope the record
/// sees; unknown keys, names and tags it doesn't carry are skipped.
#[derive(Debug, Clone)]
pub struct DetachTags {
    registry: Arc<TagTypeRegistry>,
}

impl DetachTags {
    /// The action over `registry`.
    pub const fn new(registry: Arc<TagTypeRegistry>) -> Self {
        Self { registry }
    }

    /// Detaches `selection` from `taggable`.
    ///
    /// # Errors
    ///
    /// An unsaved record, or a model of another type than `tag_type`.
    pub async fn execute(
        &self,
        taggable: &TaggableRef,
        selection: &TagSelection,
        tag_type: Option<&str>,
    ) -> Result<TagChanges, TagsError> {
        if selection.is_empty() {
            return Ok(TagChanges::none(taggable.clone()));
        }
        let registry = self.registry.clone();
        let (taggable, selection, tag_type) = (taggable.clone(), selection.clone(), tag_type.map(str::to_owned));
        tx::run(move |nested| {
            let (registry, taggable, selection, tag_type) =
                (registry.clone(), taggable.clone(), selection.clone(), tag_type.clone());
            async move {
                taggings::lock(&taggable).await?;
                let resolved = resolve::resolve(&registry, &taggable, &selection, tag_type.as_deref(), false).await?;
                let named: Vec<TagId> = resolved.all_tags().map(|tag| tag.id).collect();
                let current = taggings::current_for_write(&taggable, None, named, false, nested).await?;
                let detach: Vec<TagId> = resolved
                    .all_tags()
                    .filter(|tag| current.contains_key(&tag.id))
                    .map(|tag| tag.id)
                    .collect();
                taggings::apply(&taggable, &[], &detach, &[]).await
            }
        })
        .await
    }
}
