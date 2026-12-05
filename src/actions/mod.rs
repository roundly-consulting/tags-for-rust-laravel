//! The package's use cases. The manager calls them; call them directly when you need one
//! without the container.

pub(crate) mod attach_tags;
mod clear_deleted_taggable;
mod clear_tags;
mod create_tag;
mod delete_tag;
mod detach_tags;
mod find_or_create_tag;
mod merge_tag;
mod move_tag;
mod reorder_tags;
mod repair_tags;
mod restore_tag;
mod sync_tags;
mod update_tag;

pub use attach_tags::AttachTags;
pub use clear_deleted_taggable::ClearDeletedTaggable;
pub use clear_tags::ClearTags;
pub use create_tag::CreateTag;
pub use delete_tag::DeleteTag;
pub use detach_tags::DetachTags;
pub use find_or_create_tag::FindOrCreateTag;
pub use merge_tag::MergeTag;
pub use move_tag::MoveTag;
pub use reorder_tags::ReorderTags;
pub use repair_tags::RepairTags;
pub use restore_tag::RestoreTag;
pub use sync_tags::SyncTags;
pub use update_tag::UpdateTag;
