use crate::data::TagChanges;
use crate::error::TagsError;
use crate::hosts::TaggableRef;
use crate::keys::TagId;
use crate::support::{taggings, tx};

/// Removes every tagging of a deleted record, fixing the counts (the PHP
/// `ClearDeletedTaggableAction`): the provider runs it when a registered taggable is deleted.
#[derive(Debug, Clone, Copy, Default)]
pub struct ClearDeletedTaggable;

impl ClearDeletedTaggable {
    /// The action.
    pub const fn new() -> Self {
        Self
    }

    /// Clears the taggings of `taggable`, deleted tags' included.
    ///
    /// # Errors
    ///
    /// A database failure.
    pub async fn execute(&self, taggable: &TaggableRef) -> Result<TagChanges, TagsError> {
        let taggable = taggable.clone();
        tx::run(move |_nested| {
            let taggable = taggable.clone();
            async move {
                let current = taggings::current(&taggable, None, false, true).await?;
                let detach: Vec<TagId> = current.keys().copied().collect();
                taggings::apply(&taggable, &[], &detach, &[]).await
            }
        })
        .await
    }
}
