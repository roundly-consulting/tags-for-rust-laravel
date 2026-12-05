//! The package's events, with the PHP twin's names and fields. Like PHP's
//! `ShouldDispatchAfterCommit` events, their listeners run once the write's transaction (and any
//! transaction the caller had open) commits, and never when it rolls back.

use laravel::event::Event;
use package_toolkit_for_rust_laravel::reference::ModelRef;

use crate::models::Tag;

/// A tag was created.
#[derive(Debug, Clone, Event)]
pub struct TagCreated {
    /// The tag.
    pub tag: Tag,
}

/// A tag's name, description, slug, colour or icon changed.
#[derive(Debug, Clone, Event)]
pub struct TagUpdated {
    /// The tag, as saved.
    pub tag: Tag,
    /// The columns that changed.
    pub changed: Vec<String>,
}

/// A tag moved to another parent or position.
#[derive(Debug, Clone, Event)]
pub struct TagMoved {
    /// The tag, as saved.
    pub tag: Tag,
    /// The parent it left (`None`: it was a root).
    pub from: Option<Tag>,
    /// The parent it moved under (`None`: it is a root now).
    pub to: Option<Tag>,
}

/// Siblings were reordered.
#[derive(Debug, Clone, Event)]
pub struct TagsReordered {
    /// The type.
    pub tag_type: String,
    /// The parent (`None`: the roots).
    pub parent: Option<Tag>,
    /// The siblings, in their new order.
    pub tags: Vec<Tag>,
}

/// A tag was deleted (soft).
#[derive(Debug, Clone, Event)]
pub struct TagDeleted {
    /// The tag.
    pub tag: Tag,
    /// How many taggings were removed with it and its subtree.
    pub detached: u64,
    /// The descendants deleted with it.
    pub subtree: Vec<Tag>,
}

/// A deleted tag was restored.
#[derive(Debug, Clone, Event)]
pub struct TagRestored {
    /// The tag.
    pub tag: Tag,
}

/// A tag was merged into another.
#[derive(Debug, Clone, Event)]
pub struct TagMerged {
    /// The merged tag, now deleted.
    pub from: Tag,
    /// The surviving tag.
    pub into: Tag,
    /// Taggings moved onto it.
    pub moved: u64,
    /// Taggings dropped because the record already carried it.
    pub deduplicated: u64,
    /// Children moved under it.
    pub reparented: Vec<Tag>,
    /// Descendants deleted with the merged tag.
    pub deleted: Vec<Tag>,
}

/// Tags were attached to a record.
#[derive(Debug, Clone, Event)]
pub struct Tagged {
    /// The record.
    pub taggable: ModelRef,
    /// The tags attached.
    pub tags: Vec<Tag>,
}

/// Tags were detached from a record.
#[derive(Debug, Clone, Event)]
pub struct Untagged {
    /// The record.
    pub taggable: ModelRef,
    /// The tags detached.
    pub tags: Vec<Tag>,
}
