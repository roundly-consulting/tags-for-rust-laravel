use std::sync::Arc;

use crate::data::{StoredTag, TagChanges, TagSelection};
use crate::error::TagsError;
use crate::events::{TagCreated, TagRestored};
use crate::hosts::TaggableRef;
use crate::keys::TagId;
use crate::names;
use crate::support::drafts::TagDraft;
use crate::support::resolve::{self, Resolved};
use crate::support::{scope_key, store, taggings, tx};
use crate::types::{TagType, TagTypeRegistry};

/// Attaches tags to a record (the PHP `AttachTagsAction`): models, keys and names, a free-form
/// type creating the names no tag holds yet. A type's `max` is enforced under the record's lock.
#[derive(Debug, Clone)]
pub struct AttachTags {
    registry: Arc<TagTypeRegistry>,
}

/// Drafts for the names no tag holds yet, in the record's creation scope.
pub(crate) fn drafts_for(taggable: &TaggableRef, resolved: &Resolved) -> Result<Vec<TagDraft>, TagsError> {
    let mut drafts = Vec::new();
    for (name, missing) in &resolved.missing {
        let Some(tag_type) = resolved.types.iter().find(|seen| seen.name == *name) else {
            continue;
        };
        drafts.extend(missing_drafts(taggable, tag_type, missing)?);
    }
    Ok(drafts)
}

/// Drafts for `missing` names of `tag_type`.
pub(crate) fn missing_drafts(
    taggable: &TaggableRef,
    tag_type: &Arc<TagType>,
    missing: &[(String, translatable_for_rust_laravel::Translations)],
) -> Result<Vec<TagDraft>, TagsError> {
    let scope = taggings::creation_scope(taggable, tag_type);
    let key = scope_key::of(scope)?;
    Ok(missing
        .iter()
        .map(|(_, name)| TagDraft {
            tag_type: tag_type.clone(),
            scope: scope.cloned(),
            scope_key: key.clone(),
            name: name.clone(),
            description: translatable_for_rust_laravel::Translations::new(),
            slug: translatable_for_rust_laravel::Translations::new(),
            color: None,
            icon: None,
            parent: None,
            position: None,
            placed: false,
            replaces: false,
            orphan_as_root: true,
        })
        .collect())
}

/// Stores `drafts`, dispatching `TagCreated` / `TagRestored`.
pub(crate) async fn create_missing(drafts: &[TagDraft], nested: bool) -> Result<Vec<StoredTag>, TagsError> {
    let mut stored = Vec::new();
    for draft in drafts {
        let result = store::store(draft, Some(&names::lookup_name(&draft.name)), true, nested).await?;
        if result.created {
            TagCreated {
                tag: result.tag.clone(),
            }
            .dispatch()
            .await?;
        } else if result.restored {
            TagRestored {
                tag: result.tag.clone(),
            }
            .dispatch()
            .await?;
        }
        stored.push(result);
    }
    Ok(stored)
}

impl AttachTags {
    /// The action over `registry`.
    pub const fn new(registry: Arc<TagTypeRegistry>) -> Self {
        Self { registry }
    }

    /// Attaches `selection` to `taggable`; plain names belong to `tag_type` (else the default
    /// type).
    ///
    /// # Errors
    ///
    /// An unregistered model, an unsaved record, unknown keys or names, a foreign scope, a deleted tag, a disallowed
    /// type or a type's limit.
    pub async fn execute(
        &self,
        taggable: &TaggableRef,
        selection: &TagSelection,
        tag_type: Option<&str>,
    ) -> Result<TagChanges, TagsError> {
        self.registry.ensure_taggable(taggable)?;
        if selection.is_empty() {
            return Ok(TagChanges::none(taggable.clone()));
        }
        let names_type = resolve::type_of_names(selection, tag_type, &self.registry)?;
        let registry = self.registry.clone();
        let (taggable, selection, tag_type) = (taggable.clone(), selection.clone(), tag_type.map(str::to_owned));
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
                let resolved = resolve::resolve(&registry, &taggable, &selection, tag_type.as_deref(), true).await?;
                let drafts = drafts_for(&taggable, &resolved)?;
                let mut also: Vec<TagId> = resolved.all_tags().map(|tag| tag.id).collect();
                also.extend(store::rows_for(&drafts).await?);
                let current = taggings::current_for_write(&taggable, None, also, false, nested).await?;
                for found in &resolved.types {
                    let Some(max) = found.max else {
                        continue;
                    };
                    let carried =
                        i64::try_from(current.values().filter(|name| **name == found.name).count()).unwrap_or(i64::MAX);
                    let adding = resolved
                        .tags_of(&found.name)
                        .iter()
                        .filter(|tag| !current.contains_key(&tag.id))
                        .count()
                        + resolved.missing_of(&found.name).len();
                    let adding = i64::try_from(adding).unwrap_or(i64::MAX);
                    if adding > 0 && carried + adding > max {
                        return Err(TagsError::limit_exceeded(&found.name, max));
                    }
                }
                let stored = create_missing(&drafts, nested).await?;
                let mut attach: Vec<TagId> = Vec::new();
                for tag in resolved.all_tags().chain(stored.iter().map(|result| &result.tag)) {
                    if !current.contains_key(&tag.id) && !attach.contains(&tag.id) {
                        attach.push(tag.id);
                    }
                }
                taggings::apply(&taggable, &attach, &[], &stored).await
            }
        })
        .await
    }
}
