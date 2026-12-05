//! Validated tag drafts (the PHP twin's `TagDraft` and `TagDrafts`): input checked and normalised
//! once, before any lock is taken.

use std::sync::Arc;

use package_toolkit_for_rust_laravel::reference::ModelRef;
use translatable_for_rust_laravel::Translations;

use crate::data::TagData;
use crate::error::TagsError;
use crate::models::Tag;
use crate::names;
use crate::support::{scope_key, tree_lock};
use crate::types::TagType;

/// A tag about to be stored.
#[derive(Debug, Clone)]
pub(crate) struct TagDraft {
    pub tag_type: Arc<TagType>,
    pub scope: Option<ModelRef>,
    pub scope_key: String,
    pub name: Translations,
    pub description: Translations,
    pub slug: Translations,
    pub color: Option<String>,
    pub icon: Option<String>,
    pub parent: Option<Tag>,
    pub position: Option<i64>,
    pub placed: bool,
    pub replaces: bool,
    pub orphan_as_root: bool,
}

impl TagDraft {
    /// A draft from `data` (the PHP `TagDrafts::fromData`).
    pub(crate) fn from_data(
        tag_type: Arc<TagType>,
        data: &TagData,
        scope: Option<&ModelRef>,
        replaces: bool,
    ) -> Result<Self, TagsError> {
        if scope.is_some() && tag_type.global_only {
            return Err(TagsError::invalid_with(
                "messages.invalid.global_only",
                &[("type", &tag_type.name)],
            ));
        }
        let scope_key = scope_key::of(scope)?;
        let slug = names::slug(data.slug.as_ref().filter(|slug| !slug.is_empty_map()))?;
        if !slug.is_empty() && !tag_type.curated {
            return Err(TagsError::invalid_with(
                "messages.invalid.manual_slug_free_form",
                &[("type", &tag_type.name)],
            ));
        }
        let placed = data.parent.is_some();
        let parent = data.parent.clone().flatten();
        if let Some(parent) = &parent {
            ensure_parent(&tag_type, &scope_key, parent)?;
        }
        Ok(Self {
            scope: scope.cloned(),
            scope_key,
            name: names::name_map(&data.name)?,
            description: names::description(data.description.as_ref().filter(|text| !text.is_empty_map()))?,
            slug,
            color: names::color(data.color.as_deref())?,
            icon: names::icon(data.icon.as_deref())?,
            parent,
            position: names::position(data.position)?,
            placed,
            replaces,
            orphan_as_root: false,
            tag_type,
        })
    }

    /// The draft once its tree is locked: the parent re-read, refused when it was deleted
    /// meanwhile (the PHP `TagDrafts::underLock`).
    pub(crate) async fn under_lock(mut self, nested: bool) -> Result<Self, TagsError> {
        if !self.tag_type.hierarchical && self.position.is_none() {
            return Ok(self);
        }
        crate::support::store::lock_all(std::slice::from_ref(&self)).await?;
        let Some(parent) = &self.parent else {
            return Ok(self);
        };
        match tree_lock::read(&parent.id, nested).await? {
            Some(fresh) if !fresh.trashed() => {
                self.parent = Some(fresh);
                Ok(self)
            }
            _ => Err(TagsError::hierarchy("messages.hierarchy.parent_trashed")),
        }
    }
}

/// Checks `parent` can hold a tag of `tag_type` in `scope_key`.
pub(crate) fn ensure_parent(tag_type: &TagType, scope_key: &str, parent: &Tag) -> Result<(), TagsError> {
    if !tag_type.hierarchical {
        return Err(TagsError::flat_type(&tag_type.name));
    }
    if parent.tag_type != tag_type.name {
        return Err(TagsError::type_mismatch(&tag_type.name, &parent.tag_type));
    }
    if parent.scope_key != scope_key {
        return Err(TagsError::scope_mismatch_write(&parent.slug_text().unwrap_or_default()));
    }
    if parent.trashed() {
        return Err(TagsError::hierarchy("messages.hierarchy.parent_trashed"));
    }
    Ok(())
}
