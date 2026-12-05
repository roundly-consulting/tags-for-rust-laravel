//! A recording test double for the API (the PHP `Tags::fake()`): every write runs for real and is
//! recorded, so tests assert on what happened.

use std::sync::{Arc, Mutex, PoisonError};

use package_toolkit_for_rust_laravel::async_trait;
use package_toolkit_for_rust_laravel::reference::ModelRef;

use crate::contract::TagsApi;
use crate::data::{RepairOptions, RepairReport, TagChanges, TagData, TagInput, TagMerge, TagSelection, UpdateTagData};
use crate::enums::{TagChildren, TagOperation};
use crate::error::TagsError;
use crate::hosts::TaggableRef;
use crate::manager::TagsManager;
use crate::models::Tag;
use crate::names;
use crate::types::TagTypeRegistry;

/// What a recorded write returned.
#[derive(Debug, Clone)]
pub enum Outcome {
    /// One tag, and whether this write created or restored it.
    Tag {
        /// The tag.
        tag: Box<Tag>,
        /// Whether the write created it.
        created: bool,
        /// Whether the write restored it.
        restored: bool,
    },
    /// Reordered siblings.
    Tags(Vec<Tag>),
    /// A merge.
    Merge(Box<TagMerge>),
    /// A tagging write.
    Changes(Box<TagChanges>),
    /// A repair.
    Report(RepairReport),
}

/// One recorded write (the PHP `RecordedTagOperation`).
#[derive(Debug, Clone)]
pub struct RecordedTagOperation {
    /// The operation.
    pub operation: TagOperation,
    /// The type it named, when it named one.
    pub tag_type: Option<String>,
    /// The record it concerned, for tagging writes.
    pub taggable: Option<ModelRef>,
    /// What it returned.
    pub outcome: Outcome,
    /// Whether it changed nothing (a delete of a deleted tag, a move or reorder in place, an update
    /// with no change).
    pub no_op: bool,
}

impl RecordedTagOperation {
    /// The tagging changes, for tagging writes.
    pub fn changes(&self) -> Option<&TagChanges> {
        match &self.outcome {
            Outcome::Changes(changes) => Some(changes),
            _ => None,
        }
    }

    /// Whether the write concerned `model`.
    pub fn concerns(&self, model: &ModelRef) -> bool {
        self.taggable
            .as_ref()
            .is_some_and(|taggable| taggable.kind == model.kind && taggable.id.to_string() == model.id.to_string())
    }
}

/// The fake: runs every write through a real [`TagsManager`] and records it.
///
/// ```ignore
/// let fake = Arc::new(TagsFake::new(registry));
/// app.swap_as(fake.clone() as Arc<dyn TagsApi>);
/// article.attach_tags(["rust"], None).await?;
/// fake.assert_tagged(&article_ref, Some(&["rust"]), None);
/// ```
#[derive(Debug)]
pub struct TagsFake {
    manager: TagsManager,
    recorded: Mutex<Vec<RecordedTagOperation>>,
}

async fn stored(tag: &Tag) -> Result<Option<Tag>, TagsError> {
    Ok(Tag::query().filter(Tag::id.eq(tag.id)).first().await?)
}

fn tag_outcome(tag: Tag, created: bool, restored: bool) -> Outcome {
    Outcome::Tag {
        tag: Box::new(tag),
        created,
        restored,
    }
}

impl TagsFake {
    /// A fake over `registry`.
    pub fn new(registry: Arc<TagTypeRegistry>) -> Self {
        Self {
            manager: TagsManager::new(registry),
            recorded: Mutex::new(Vec::new()),
        }
    }

    fn record(
        &self,
        operation: TagOperation,
        tag_type: Option<&str>,
        taggable: Option<&TaggableRef>,
        outcome: Outcome,
        no_op: bool,
    ) {
        self.recorded
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(RecordedTagOperation {
                operation,
                tag_type: tag_type.map(str::to_owned),
                taggable: taggable.map(|taggable| taggable.reference.clone()),
                outcome,
                no_op,
            });
    }

    /// The recorded writes, of one operation or all.
    pub fn recorded(&self, operation: Option<TagOperation>) -> Vec<RecordedTagOperation> {
        self.recorded
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .filter(|recorded| operation.is_none_or(|operation| recorded.operation == operation))
            .cloned()
            .collect()
    }

    /// Asserts nothing was written.
    ///
    /// # Panics
    ///
    /// When something was.
    #[track_caller]
    pub fn assert_nothing_happened(&self) {
        let count = self.recorded(None).len();
        assert!(count == 0, "Expected no tag operations, but {count} were recorded.");
    }

    fn effects(
        &self,
        operations: &[TagOperation],
        model: Option<&ModelRef>,
        tag_type: Option<&str>,
        attached: bool,
    ) -> Vec<Tag> {
        let mut tags = Vec::new();
        for recorded in self.recorded(None) {
            let Some(changes) = recorded.changes() else {
                continue;
            };
            if !operations.contains(&recorded.operation) || model.is_some_and(|model| !recorded.concerns(model)) {
                continue;
            }
            let changes = match tag_type {
                Some(name) => changes.of_type(name),
                None => changes.clone(),
            };
            tags.extend(if attached { changes.attached } else { changes.detached });
        }
        tags
    }

    fn contains(tags: &[Tag], expected: &str) -> bool {
        let slug = names::slugify(expected, &names::current_locale());
        tags.iter()
            .any(|tag| tag.key_text() == expected || tag.slug_text().as_deref() == Some(slug.as_str()))
    }

    /// Asserts tags were attached to `model` (attach or sync), optionally these ones (by name or
    /// key) and of one type.
    ///
    /// # Panics
    ///
    /// When none were, or one is missing.
    #[track_caller]
    pub fn assert_tagged(&self, model: &ModelRef, tags: Option<&[&str]>, tag_type: Option<&str>) {
        let attached = self.effects(&[TagOperation::Attach, TagOperation::Sync], Some(model), tag_type, true);
        assert!(
            !attached.is_empty(),
            "Expected tags to be attached to the model, but none were."
        );
        for tag in tags.unwrap_or_default() {
            assert!(
                Self::contains(&attached, tag),
                "Expected the tag [{tag}] to be attached to the model, but it was not."
            );
        }
    }

    /// Asserts no tag was attached anywhere.
    ///
    /// # Panics
    ///
    /// When one was.
    #[track_caller]
    pub fn assert_nothing_tagged(&self) {
        let count = self
            .effects(&[TagOperation::Attach, TagOperation::Sync], None, None, true)
            .len();
        assert!(count == 0, "Expected no tags to be attached, but {count} were.");
    }

    /// Asserts tags were detached from `model` (detach, sync or clear).
    ///
    /// # Panics
    ///
    /// When none were, or one is missing.
    #[track_caller]
    pub fn assert_untagged(&self, model: &ModelRef, tags: Option<&[&str]>, tag_type: Option<&str>) {
        let detached = self.effects(
            &[TagOperation::Detach, TagOperation::Sync, TagOperation::Clear],
            Some(model),
            tag_type,
            false,
        );
        assert!(
            !detached.is_empty(),
            "Expected tags to be detached from the model, but none were."
        );
        for tag in tags.unwrap_or_default() {
            assert!(
                Self::contains(&detached, tag),
                "Expected the tag [{tag}] to be detached from the model, but it was not."
            );
        }
    }

    /// Asserts no tag was detached anywhere.
    ///
    /// # Panics
    ///
    /// When one was.
    #[track_caller]
    pub fn assert_nothing_untagged(&self) {
        let count = self
            .effects(
                &[TagOperation::Detach, TagOperation::Sync, TagOperation::Clear],
                None,
                None,
                false,
            )
            .len();
        assert!(count == 0, "Expected no tags to be detached, but {count} were.");
    }

    /// Asserts `model`'s tags of `tag_type` were synced.
    ///
    /// # Panics
    ///
    /// When they weren't.
    #[track_caller]
    pub fn assert_synced(&self, model: &ModelRef, tag_type: &str) {
        let default = self
            .manager
            .registry()
            .default_type()
            .ok()
            .flatten()
            .map(|found| found.name.clone());
        let synced = self.recorded(Some(TagOperation::Sync)).iter().any(|recorded| {
            recorded.concerns(model)
                && recorded.tag_type.clone().or_else(|| default.clone()).as_deref() == Some(tag_type)
        });
        assert!(
            synced,
            "Expected the model's [{tag_type}] tags to be synced, but they were not."
        );
    }

    /// Asserts no sync was recorded.
    ///
    /// # Panics
    ///
    /// When one was.
    #[track_caller]
    pub fn assert_nothing_synced(&self) {
        let count = self.recorded(Some(TagOperation::Sync)).len();
        assert!(
            count == 0,
            "Expected no tags to be synced, but {count} syncs were recorded."
        );
    }

    /// Asserts `model`'s tags (of `tag_type`, or all) were cleared.
    ///
    /// # Panics
    ///
    /// When they weren't.
    #[track_caller]
    pub fn assert_cleared(&self, model: &ModelRef, tag_type: Option<&str>) {
        let cleared = self.recorded(Some(TagOperation::Clear)).iter().any(|recorded| {
            recorded.concerns(model)
                && (tag_type.is_none() || recorded.tag_type.is_none() || recorded.tag_type.as_deref() == tag_type)
        });
        match tag_type {
            None => assert!(cleared, "Expected the model's tags to be cleared, but they were not."),
            Some(name) => assert!(
                cleared,
                "Expected the model's [{name}] tags to be cleared, but they were not."
            ),
        }
    }

    /// Asserts no clear was recorded.
    ///
    /// # Panics
    ///
    /// When one was.
    #[track_caller]
    pub fn assert_nothing_cleared(&self) {
        let count = self.recorded(Some(TagOperation::Clear)).len();
        assert!(
            count == 0,
            "Expected no tags to be cleared, but {count} clears were recorded."
        );
    }

    fn created(&self) -> Vec<Tag> {
        let mut tags = Vec::new();
        for recorded in self.recorded(None) {
            if let Outcome::Tag { tag, created, restored } = &recorded.outcome {
                let counts = match recorded.operation {
                    TagOperation::CreateTag => !restored,
                    TagOperation::FindOrCreateTag => *created,
                    _ => false,
                };
                if counts {
                    tags.push((**tag).clone());
                }
            }
            if let Some(changes) = recorded.changes() {
                tags.extend(changes.created.iter().cloned());
            }
        }
        tags
    }

    fn restored(&self) -> Vec<Tag> {
        let mut tags = Vec::new();
        for recorded in self.recorded(None) {
            if let Outcome::Tag {
                tag, restored: true, ..
            } = &recorded.outcome
                && matches!(
                    recorded.operation,
                    TagOperation::RestoreTag | TagOperation::CreateTag | TagOperation::FindOrCreateTag
                )
            {
                tags.push((**tag).clone());
            }
            if let Some(changes) = recorded.changes() {
                tags.extend(changes.restored.iter().cloned());
            }
        }
        tags
    }

    fn tags_of(&self, operation: TagOperation) -> Vec<Tag> {
        self.recorded(Some(operation))
            .into_iter()
            .filter(|recorded| !recorded.no_op)
            .filter_map(|recorded| match recorded.outcome {
                Outcome::Tag { tag, .. } => Some(*tag),
                _ => None,
            })
            .collect()
    }

    #[track_caller]
    fn assert_catalog(tags: &[Tag], verb: &str, matching: Option<&dyn Fn(&Tag) -> bool>) {
        let found = tags.iter().any(|tag| matching.is_none_or(|matching| matching(tag)));
        match matching {
            None => assert!(found, "Expected a tag to be {verb}, but none was."),
            Some(_) => assert!(found, "Expected a tag to be {verb}, but none matched the callback."),
        }
    }

    #[track_caller]
    fn assert_no_catalog(tags: &[Tag], verb: &str) {
        let count = tags.len();
        assert!(count == 0, "Expected no tag to be {verb}, but {count} were.");
    }

    /// Asserts a tag was created (optionally one matching `matching`).
    ///
    /// # Panics
    ///
    /// When none was.
    #[track_caller]
    pub fn assert_tag_created(&self, matching: Option<&dyn Fn(&Tag) -> bool>) {
        Self::assert_catalog(&self.created(), "created", matching);
    }

    /// Asserts no tag was created.
    ///
    /// # Panics
    ///
    /// When one was.
    #[track_caller]
    pub fn assert_no_tag_created(&self) {
        Self::assert_no_catalog(&self.created(), "created");
    }

    /// Asserts a tag was updated.
    ///
    /// # Panics
    ///
    /// When none was.
    #[track_caller]
    pub fn assert_tag_updated(&self, matching: Option<&dyn Fn(&Tag) -> bool>) {
        Self::assert_catalog(&self.tags_of(TagOperation::UpdateTag), "updated", matching);
    }

    /// Asserts no tag was updated.
    ///
    /// # Panics
    ///
    /// When one was.
    #[track_caller]
    pub fn assert_no_tag_updated(&self) {
        Self::assert_no_catalog(&self.tags_of(TagOperation::UpdateTag), "updated");
    }

    /// Asserts a tag was moved.
    ///
    /// # Panics
    ///
    /// When none was.
    #[track_caller]
    pub fn assert_tag_moved(&self, matching: Option<&dyn Fn(&Tag) -> bool>) {
        Self::assert_catalog(&self.tags_of(TagOperation::MoveTag), "moved", matching);
    }

    /// Asserts no tag was moved.
    ///
    /// # Panics
    ///
    /// When one was.
    #[track_caller]
    pub fn assert_no_tag_moved(&self) {
        Self::assert_no_catalog(&self.tags_of(TagOperation::MoveTag), "moved");
    }

    /// Asserts a tag was deleted.
    ///
    /// # Panics
    ///
    /// When none was.
    #[track_caller]
    pub fn assert_tag_deleted(&self, matching: Option<&dyn Fn(&Tag) -> bool>) {
        Self::assert_catalog(&self.tags_of(TagOperation::DeleteTag), "deleted", matching);
    }

    /// Asserts no tag was deleted.
    ///
    /// # Panics
    ///
    /// When one was.
    #[track_caller]
    pub fn assert_no_tag_deleted(&self) {
        Self::assert_no_catalog(&self.tags_of(TagOperation::DeleteTag), "deleted");
    }

    /// Asserts a tag was restored.
    ///
    /// # Panics
    ///
    /// When none was.
    #[track_caller]
    pub fn assert_tag_restored(&self, matching: Option<&dyn Fn(&Tag) -> bool>) {
        Self::assert_catalog(&self.restored(), "restored", matching);
    }

    /// Asserts no tag was restored.
    ///
    /// # Panics
    ///
    /// When one was.
    #[track_caller]
    pub fn assert_no_tag_restored(&self) {
        Self::assert_no_catalog(&self.restored(), "restored");
    }

    fn merges(&self) -> Vec<TagMerge> {
        self.recorded(Some(TagOperation::MergeTag))
            .into_iter()
            .filter_map(|recorded| match recorded.outcome {
                Outcome::Merge(merge) => Some(*merge),
                _ => None,
            })
            .collect()
    }

    /// Asserts a tag was merged (optionally a merge matching `matching`).
    ///
    /// # Panics
    ///
    /// When none was.
    #[track_caller]
    pub fn assert_tag_merged(&self, matching: Option<&dyn Fn(&TagMerge) -> bool>) {
        let found = self
            .merges()
            .iter()
            .any(|merge| matching.is_none_or(|matching| matching(merge)));
        match matching {
            None => assert!(found, "Expected a tag to be merged, but none was."),
            Some(_) => assert!(found, "Expected a tag to be merged, but none matched the callback."),
        }
    }

    /// Asserts no tag was merged.
    ///
    /// # Panics
    ///
    /// When one was.
    #[track_caller]
    pub fn assert_no_tag_merged(&self) {
        let count = self.merges().len();
        assert!(count == 0, "Expected no tag to be merged, but {count} were.");
    }

    fn reorders(&self) -> Vec<RecordedTagOperation> {
        self.recorded(Some(TagOperation::ReorderTags))
            .into_iter()
            .filter(|recorded| !recorded.no_op)
            .collect()
    }

    /// Asserts tags were reordered (of one type, or any).
    ///
    /// # Panics
    ///
    /// When none were.
    #[track_caller]
    pub fn assert_tags_reordered(&self, tag_type: Option<&str>) {
        let found = self
            .reorders()
            .iter()
            .any(|recorded| tag_type.is_none() || recorded.tag_type.as_deref() == tag_type);
        match tag_type {
            None => assert!(found, "Expected tags to be reordered, but none were."),
            Some(name) => assert!(found, "Expected tags of type [{name}] to be reordered, but none were."),
        }
    }

    /// Asserts nothing was reordered.
    ///
    /// # Panics
    ///
    /// When something was.
    #[track_caller]
    pub fn assert_no_tags_reordered(&self) {
        let count = self.reorders().len();
        assert!(
            count == 0,
            "Expected no tags to be reordered, but {count} reorders were recorded."
        );
    }

    /// Asserts a repair ran (optionally one whose report matches `matching`).
    ///
    /// # Panics
    ///
    /// When none did.
    #[track_caller]
    pub fn assert_repaired(&self, matching: Option<&dyn Fn(&RepairReport) -> bool>) {
        let reports: Vec<RepairReport> = self
            .recorded(Some(TagOperation::Repair))
            .into_iter()
            .filter_map(|recorded| match recorded.outcome {
                Outcome::Report(report) => Some(report),
                _ => None,
            })
            .collect();
        assert!(!reports.is_empty(), "Expected tags to be repaired, but they were not.");
        if let Some(matching) = matching {
            assert!(
                reports.iter().any(matching),
                "Expected a repair, but none matched the callback."
            );
        }
    }

    /// Asserts no repair ran.
    ///
    /// # Panics
    ///
    /// When one did.
    #[track_caller]
    pub fn assert_nothing_repaired(&self) {
        let count = self.recorded(Some(TagOperation::Repair)).len();
        assert!(count == 0, "Expected no repairs, but {count} were recorded.");
    }
}

/// The fields an update or move changes.
#[derive(PartialEq)]
struct Shape {
    path: String,
    parent: Option<String>,
    position: i64,
    name: String,
    slug: String,
    description: Option<String>,
    color: Option<String>,
    icon: Option<String>,
}

fn shape(tag: &Tag) -> Shape {
    Shape {
        path: tag.path.clone(),
        parent: tag.parent_text(),
        position: tag.position,
        name: serde_json::to_string(&tag.name).unwrap_or_default(),
        slug: serde_json::to_string(&tag.slug).unwrap_or_default(),
        description: serde_json::to_string(&tag.description).ok(),
        color: tag.color.clone(),
        icon: tag.icon.clone(),
    }
}

#[async_trait]
impl TagsApi for TagsFake {
    fn registry(&self) -> &Arc<TagTypeRegistry> {
        self.manager.registry()
    }

    async fn create_tag(&self, tag_type: &str, data: TagData, scope: Option<&ModelRef>) -> Result<Tag, TagsError> {
        let stored = self.manager.create_stored(tag_type, data, scope).await?;
        self.record(
            TagOperation::CreateTag,
            Some(tag_type),
            None,
            tag_outcome(stored.tag.clone(), stored.created, stored.restored),
            false,
        );
        Ok(stored.tag)
    }

    async fn find_or_create_tag(
        &self,
        tag_type: &str,
        data: TagData,
        scope: Option<&ModelRef>,
    ) -> Result<Tag, TagsError> {
        let stored = self.manager.find_or_create_stored(tag_type, data, scope).await?;
        self.record(
            TagOperation::FindOrCreateTag,
            Some(tag_type),
            None,
            tag_outcome(stored.tag.clone(), stored.created, stored.restored),
            false,
        );
        Ok(stored.tag)
    }

    async fn update_tag(&self, tag: &Tag, data: UpdateTagData) -> Result<Tag, TagsError> {
        let before = stored(tag).await?;
        let result = self.manager.update_tag(tag, data).await?;
        let no_op = before.is_some_and(|before| shape(&before) == shape(&result));
        self.record(
            TagOperation::UpdateTag,
            Some(&tag.tag_type),
            None,
            tag_outcome(result.clone(), false, false),
            no_op,
        );
        Ok(result)
    }

    async fn move_tag(&self, tag: &Tag, under: Option<&Tag>, position: Option<i64>) -> Result<Tag, TagsError> {
        let before = stored(tag).await?;
        let result = self.manager.move_tag(tag, under, position).await?;
        let no_op = before.is_some_and(|before| shape(&before) == shape(&result));
        self.record(
            TagOperation::MoveTag,
            Some(&tag.tag_type),
            None,
            tag_outcome(result.clone(), false, false),
            no_op,
        );
        Ok(result)
    }

    async fn reorder_tags(
        &self,
        tag_type: &str,
        scope: Option<&ModelRef>,
        parent: Option<&Tag>,
        order: Vec<TagInput>,
    ) -> Result<Vec<Tag>, TagsError> {
        let keys = crate::support::scope_key::of(scope)?;
        let before: Vec<(String, i64)> = Tag::query()
            .filter(Tag::live())
            .filter(Tag::tag_type.eq(tag_type.to_owned()))
            .filter(Tag::scope_key.eq(keys))
            .filter(match parent {
                Some(parent) => Tag::parent_id.eq(Some(parent.id)),
                None => Tag::parent_id.is_null(),
            })
            .get()
            .await?
            .iter()
            .map(|tag| (tag.key_text(), tag.position))
            .collect();
        let result = self.manager.reorder_tags(tag_type, scope, parent, order).await?;
        let no_op = (0_i64..).zip(&result).all(|(index, tag)| {
            before
                .iter()
                .any(|(key, position)| *key == tag.key_text() && *position == index)
        });
        self.record(
            TagOperation::ReorderTags,
            Some(tag_type),
            None,
            Outcome::Tags(result.clone()),
            no_op,
        );
        Ok(result)
    }

    async fn delete_tag(&self, tag: &Tag, children: TagChildren) -> Result<Tag, TagsError> {
        let no_op = stored(tag).await?.is_none_or(|row| row.trashed());
        let result = self.manager.delete_tag(tag, children).await?;
        self.record(
            TagOperation::DeleteTag,
            Some(&tag.tag_type),
            None,
            tag_outcome(result.clone(), false, false),
            no_op,
        );
        Ok(result)
    }

    async fn merge_tag(&self, from: &Tag, into: &Tag, children: TagChildren) -> Result<TagMerge, TagsError> {
        let result = self.manager.merge_tag(from, into, children).await?;
        self.record(
            TagOperation::MergeTag,
            Some(&from.tag_type),
            None,
            Outcome::Merge(Box::new(result.clone())),
            false,
        );
        Ok(result)
    }

    async fn restore_tag(&self, tag: &Tag) -> Result<Tag, TagsError> {
        let restored = stored(tag).await?.is_some_and(|row| row.trashed());
        let result = self.manager.restore_tag(tag).await?;
        self.record(
            TagOperation::RestoreTag,
            Some(&tag.tag_type),
            None,
            tag_outcome(result.clone(), false, restored),
            false,
        );
        Ok(result)
    }

    async fn attach(
        &self,
        taggable: &TaggableRef,
        tags: TagSelection,
        tag_type: Option<&str>,
    ) -> Result<TagChanges, TagsError> {
        let changes = self.manager.attach(taggable, tags, tag_type).await?;
        self.record(
            TagOperation::Attach,
            tag_type,
            Some(taggable),
            Outcome::Changes(Box::new(changes.clone())),
            false,
        );
        Ok(changes)
    }

    async fn detach(
        &self,
        taggable: &TaggableRef,
        tags: TagSelection,
        tag_type: Option<&str>,
    ) -> Result<TagChanges, TagsError> {
        let changes = self.manager.detach(taggable, tags, tag_type).await?;
        self.record(
            TagOperation::Detach,
            tag_type,
            Some(taggable),
            Outcome::Changes(Box::new(changes.clone())),
            false,
        );
        Ok(changes)
    }

    async fn sync(
        &self,
        taggable: &TaggableRef,
        tags: TagSelection,
        tag_type: Option<&str>,
    ) -> Result<TagChanges, TagsError> {
        let changes = self.manager.sync(taggable, tags, tag_type).await?;
        self.record(
            TagOperation::Sync,
            tag_type,
            Some(taggable),
            Outcome::Changes(Box::new(changes.clone())),
            false,
        );
        Ok(changes)
    }

    async fn clear(&self, taggable: &TaggableRef, tag_type: Option<&str>) -> Result<TagChanges, TagsError> {
        let changes = self.manager.clear(taggable, tag_type).await?;
        self.record(
            TagOperation::Clear,
            tag_type,
            Some(taggable),
            Outcome::Changes(Box::new(changes.clone())),
            false,
        );
        Ok(changes)
    }

    async fn clear_deleted(&self, taggable: &TaggableRef) -> Result<TagChanges, TagsError> {
        let changes = self.manager.clear_deleted(taggable).await?;
        self.record(
            TagOperation::Clear,
            None,
            Some(taggable),
            Outcome::Changes(Box::new(changes.clone())),
            false,
        );
        Ok(changes)
    }

    async fn repair(&self, options: RepairOptions) -> Result<RepairReport, TagsError> {
        let report = self.manager.repair(options).await?;
        self.record(TagOperation::Repair, None, None, Outcome::Report(report.clone()), false);
        Ok(report)
    }
}
