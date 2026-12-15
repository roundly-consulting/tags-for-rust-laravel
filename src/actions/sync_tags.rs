use std::sync::Arc;

use crate::actions::attach_tags::{create_missing, missing_drafts};
use crate::data::{TagChanges, TagSelection};
use crate::error::TagsError;
use crate::hosts::TaggableRef;
use crate::keys::TagId;
use crate::support::{resolve, store, taggings, tx};
use crate::types::TagTypeRegistry;

/// Replaces a record's tags of one type with a selection (the PHP `SyncTagsAction`).
#[derive(Debug, Clone)]
pub struct SyncTags {
    registry: Arc<TagTypeRegistry>,
}

impl SyncTags {
    /// The action over `registry`.
    pub const fn new(registry: Arc<TagTypeRegistry>) -> Self {
        Self { registry }
    }

    /// Makes `selection` the tags of `tag_type` (else the default type) on `taggable`.
    ///
    /// # Errors
    ///
    /// An unregistered model, no type, an unsaved record, unknown keys or names, a foreign scope, a deleted tag, a
    /// disallowed type or the type's limit.
    pub async fn execute(
        &self,
        taggable: &TaggableRef,
        selection: &TagSelection,
        tag_type: Option<&str>,
    ) -> Result<TagChanges, TagsError> {
        self.registry.ensure_taggable(taggable)?;
        let tag_type = match tag_type {
            Some(name) => self.registry.resolve(name)?,
            None => self.registry.default_type()?.ok_or_else(TagsError::type_required)?,
        };
        let names_type = resolve::type_of_names(selection, Some(&tag_type.name), &self.registry)?;
        let registry = self.registry.clone();
        let (taggable, selection) = (taggable.clone(), selection.clone());
        tx::run(move |nested| {
            let (registry, taggable, selection, tag_type, names_type) = (
                registry.clone(),
                taggable.clone(),
                selection.clone(),
                tag_type.clone(),
                names_type.clone(),
            );
            async move {
                taggings::lock_tree_for_names(&taggable, names_type.as_deref()).await?;
                taggings::lock(&taggable).await?;
                let resolved = resolve::resolve(&registry, &taggable, &selection, Some(&tag_type.name), true).await?;
                let mut tags = resolved.tags_of(&tag_type.name);
                let missing = resolved.missing_of(&tag_type.name);
                if let Some(max) = tag_type.max
                    && i64::try_from(tags.len() + missing.len()).unwrap_or(i64::MAX) > max
                {
                    return Err(TagsError::limit_exceeded(&tag_type.name, max));
                }
                let drafts = missing_drafts(&taggable, &tag_type, &missing)?;
                let mut also: Vec<TagId> = tags.iter().map(|tag| tag.id).collect();
                also.extend(store::rows_for(&drafts).await?);
                let current = taggings::current_for_write(&taggable, Some(&tag_type.name), also, true, nested).await?;
                let stored = create_missing(&drafts, nested).await?;
                tags.extend(stored.iter().map(|result| result.tag.clone()));
                let mut desired: Vec<TagId> = Vec::new();
                for tag in &tags {
                    if !desired.contains(&tag.id) {
                        desired.push(tag.id);
                    }
                }
                let attach: Vec<TagId> = desired
                    .iter()
                    .filter(|key| !current.contains_key(key))
                    .copied()
                    .collect();
                let detach: Vec<TagId> = current.keys().filter(|key| !desired.contains(key)).copied().collect();
                taggings::apply(&taggable, &attach, &detach, &stored).await
            }
        })
        .await
    }
}
