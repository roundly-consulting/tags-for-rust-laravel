//! The package's API contract (the PHP `Tags` facade's root): every write goes through it, so
//! the [`TagsFake`](crate::TagsFake) sees each one.

use std::sync::Arc;

use package_toolkit_for_rust_laravel::async_trait;
use package_toolkit_for_rust_laravel::reference::ModelRef;

use crate::data::{RepairOptions, RepairReport, TagChanges, TagData, TagInput, TagMerge, TagSelection, UpdateTagData};
use crate::enums::TagChildren;
use crate::error::TagsError;
use crate::hosts::TaggableRef;
use crate::models::Tag;
use crate::types::TagTypeRegistry;

/// Everything the package writes, as registered in the container.
#[async_trait]
pub trait TagsApi: Send + Sync {
    /// The type registry and the registered host models.
    fn registry(&self) -> &Arc<TagTypeRegistry>;

    /// Creates a tag (or restores the deleted holder of its slug).
    async fn create_tag(&self, tag_type: &str, data: TagData, scope: Option<&ModelRef>) -> Result<Tag, TagsError>;

    /// Finds a tag by name, in the scope then globally, or creates it.
    async fn find_or_create_tag(
        &self,
        tag_type: &str,
        data: TagData,
        scope: Option<&ModelRef>,
    ) -> Result<Tag, TagsError>;

    /// Changes a tag's names, description, slugs, colour or icon.
    async fn update_tag(&self, tag: &Tag, data: UpdateTagData) -> Result<Tag, TagsError>;

    /// Moves a tag under another parent and/or to a position.
    async fn move_tag(&self, tag: &Tag, under: Option<&Tag>, position: Option<i64>) -> Result<Tag, TagsError>;

    /// Orders the children of `parent` (`None`: the roots).
    async fn reorder_tags(
        &self,
        tag_type: &str,
        scope: Option<&ModelRef>,
        parent: Option<&Tag>,
        order: Vec<TagInput>,
    ) -> Result<Vec<Tag>, TagsError>;

    /// Deletes a tag (soft).
    async fn delete_tag(&self, tag: &Tag, children: TagChildren) -> Result<Tag, TagsError>;

    /// Merges `from` into `into`.
    async fn merge_tag(&self, from: &Tag, into: &Tag, children: TagChildren) -> Result<TagMerge, TagsError>;

    /// Restores a deleted tag.
    async fn restore_tag(&self, tag: &Tag) -> Result<Tag, TagsError>;

    /// Attaches tags to a record.
    async fn attach(
        &self,
        taggable: &TaggableRef,
        tags: TagSelection,
        tag_type: Option<&str>,
    ) -> Result<TagChanges, TagsError>;

    /// Detaches tags from a record.
    async fn detach(
        &self,
        taggable: &TaggableRef,
        tags: TagSelection,
        tag_type: Option<&str>,
    ) -> Result<TagChanges, TagsError>;

    /// Replaces a record's tags of one type.
    async fn sync(
        &self,
        taggable: &TaggableRef,
        tags: TagSelection,
        tag_type: Option<&str>,
    ) -> Result<TagChanges, TagsError>;

    /// Removes a record's tags, of one type or all.
    async fn clear(&self, taggable: &TaggableRef, tag_type: Option<&str>) -> Result<TagChanges, TagsError>;

    /// Removes every tagging of a deleted record.
    async fn clear_deleted(&self, taggable: &TaggableRef) -> Result<TagChanges, TagsError>;

    /// Repairs drifted paths, scope keys, counts and orphaned taggings.
    async fn repair(&self, options: RepairOptions) -> Result<RepairReport, TagsError>;
}
