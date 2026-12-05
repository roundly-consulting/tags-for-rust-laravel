//! The contract's implementation: one action per method.

use std::sync::Arc;

use package_toolkit_for_rust_laravel::async_trait;
use package_toolkit_for_rust_laravel::reference::ModelRef;

use crate::actions::{
    AttachTags, ClearDeletedTaggable, ClearTags, CreateTag, DeleteTag, DetachTags, FindOrCreateTag, MergeTag, MoveTag,
    ReorderTags, RepairTags, RestoreTag, SyncTags, UpdateTag,
};
use crate::contract::TagsApi;
use crate::data::{RepairOptions, RepairReport, TagChanges, TagData, TagInput, TagMerge, TagSelection, UpdateTagData};
use crate::enums::TagChildren;
use crate::error::TagsError;
use crate::hosts::TaggableRef;
use crate::models::Tag;
use crate::types::TagTypeRegistry;

/// The package's API over one type registry (the PHP `TagsManager`).
#[derive(Debug, Clone)]
pub struct TagsManager {
    registry: Arc<TagTypeRegistry>,
}

impl TagsManager {
    /// The manager over `registry`.
    pub const fn new(registry: Arc<TagTypeRegistry>) -> Self {
        Self { registry }
    }

    pub(crate) async fn create_stored(
        &self,
        tag_type: &str,
        data: TagData,
        scope: Option<&ModelRef>,
    ) -> Result<crate::data::StoredTag, TagsError> {
        CreateTag::new(self.registry.clone())
            .execute_stored(tag_type, data, scope)
            .await
    }

    pub(crate) async fn find_or_create_stored(
        &self,
        tag_type: &str,
        data: TagData,
        scope: Option<&ModelRef>,
    ) -> Result<crate::data::StoredTag, TagsError> {
        FindOrCreateTag::new(self.registry.clone())
            .execute_stored(tag_type, data, scope)
            .await
    }
}

#[async_trait]
impl TagsApi for TagsManager {
    fn registry(&self) -> &Arc<TagTypeRegistry> {
        &self.registry
    }

    async fn create_tag(&self, tag_type: &str, data: TagData, scope: Option<&ModelRef>) -> Result<Tag, TagsError> {
        CreateTag::new(self.registry.clone())
            .execute(tag_type, data, scope)
            .await
    }

    async fn find_or_create_tag(
        &self,
        tag_type: &str,
        data: TagData,
        scope: Option<&ModelRef>,
    ) -> Result<Tag, TagsError> {
        FindOrCreateTag::new(self.registry.clone())
            .execute(tag_type, data, scope)
            .await
    }

    async fn update_tag(&self, tag: &Tag, data: UpdateTagData) -> Result<Tag, TagsError> {
        UpdateTag::new(self.registry.clone()).execute(tag, data).await
    }

    async fn move_tag(&self, tag: &Tag, under: Option<&Tag>, position: Option<i64>) -> Result<Tag, TagsError> {
        MoveTag::new(self.registry.clone()).execute(tag, under, position).await
    }

    async fn reorder_tags(
        &self,
        tag_type: &str,
        scope: Option<&ModelRef>,
        parent: Option<&Tag>,
        order: Vec<TagInput>,
    ) -> Result<Vec<Tag>, TagsError> {
        ReorderTags::new(self.registry.clone())
            .execute(tag_type, scope, parent, order)
            .await
    }

    async fn delete_tag(&self, tag: &Tag, children: TagChildren) -> Result<Tag, TagsError> {
        DeleteTag::new(self.registry.clone()).execute(tag, children).await
    }

    async fn merge_tag(&self, from: &Tag, into: &Tag, children: TagChildren) -> Result<TagMerge, TagsError> {
        MergeTag::new(self.registry.clone()).execute(from, into, children).await
    }

    async fn restore_tag(&self, tag: &Tag) -> Result<Tag, TagsError> {
        RestoreTag::new(self.registry.clone()).execute(tag).await
    }

    async fn attach(
        &self,
        taggable: &TaggableRef,
        tags: TagSelection,
        tag_type: Option<&str>,
    ) -> Result<TagChanges, TagsError> {
        AttachTags::new(self.registry.clone())
            .execute(taggable, &tags, tag_type)
            .await
    }

    async fn detach(
        &self,
        taggable: &TaggableRef,
        tags: TagSelection,
        tag_type: Option<&str>,
    ) -> Result<TagChanges, TagsError> {
        DetachTags::new(self.registry.clone())
            .execute(taggable, &tags, tag_type)
            .await
    }

    async fn sync(
        &self,
        taggable: &TaggableRef,
        tags: TagSelection,
        tag_type: Option<&str>,
    ) -> Result<TagChanges, TagsError> {
        SyncTags::new(self.registry.clone())
            .execute(taggable, &tags, tag_type)
            .await
    }

    async fn clear(&self, taggable: &TaggableRef, tag_type: Option<&str>) -> Result<TagChanges, TagsError> {
        ClearTags::new(self.registry.clone()).execute(taggable, tag_type).await
    }

    async fn clear_deleted(&self, taggable: &TaggableRef) -> Result<TagChanges, TagsError> {
        ClearDeletedTaggable::new().execute(taggable).await
    }

    async fn repair(&self, options: RepairOptions) -> Result<RepairReport, TagsError> {
        RepairTags::new().execute(options).await
    }
}
