//! The package's closed sets, with the PHP twin's values and translated labels.

use enums_for_rust_laravel::Helpers;
use laravel::prelude::*;
use serde::{Deserialize, Serialize};

/// What happens to a tag's children when it is deleted or merged.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Enum, Helpers)]
#[serde(rename_all = "snake_case")]
#[helpers(translated_labels = "tags::enums.tag_children")]
#[derive(Default)]
pub enum TagChildren {
    /// Refuse while it has children (the default).
    #[default]
    Refuse,
    /// Move the children to the tag's parent (or the merge target).
    Reparent,
    /// Delete the whole subtree.
    Delete,
}

impl TagChildren {
    /// Every case, in declaration order.
    pub const ALL: [Self; 3] = [Self::Refuse, Self::Reparent, Self::Delete];

    /// The PHP value.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Refuse => "refuse",
            Self::Reparent => "reparent",
            Self::Delete => "delete",
        }
    }

    /// The case with the PHP value `value`.
    #[must_use]
    pub fn from_value(value: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|case| case.as_str() == value)
    }
}

impl std::fmt::Display for TagChildren {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// Every write the API funnels through, as the fake records it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Enum, Helpers)]
#[serde(rename_all = "snake_case")]
#[helpers(translated_labels = "tags::enums.tag_operation")]
pub enum TagOperation {
    /// Attach tags.
    Attach,
    /// Detach tags.
    Detach,
    /// Sync tags.
    Sync,
    /// Clear tags.
    Clear,
    /// Create a tag.
    CreateTag,
    /// Find or create a tag.
    FindOrCreateTag,
    /// Update a tag.
    UpdateTag,
    /// Move a tag.
    MoveTag,
    /// Reorder tags.
    ReorderTags,
    /// Delete a tag.
    DeleteTag,
    /// Restore a tag.
    RestoreTag,
    /// Merge a tag.
    MergeTag,
    /// Repair tags.
    Repair,
}

impl TagOperation {
    /// Every case, in declaration order.
    pub const ALL: [Self; 13] = [
        Self::Attach,
        Self::Detach,
        Self::Sync,
        Self::Clear,
        Self::CreateTag,
        Self::FindOrCreateTag,
        Self::UpdateTag,
        Self::MoveTag,
        Self::ReorderTags,
        Self::DeleteTag,
        Self::RestoreTag,
        Self::MergeTag,
        Self::Repair,
    ];

    /// The PHP value.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Attach => "attach",
            Self::Detach => "detach",
            Self::Sync => "sync",
            Self::Clear => "clear",
            Self::CreateTag => "create_tag",
            Self::FindOrCreateTag => "find_or_create_tag",
            Self::UpdateTag => "update_tag",
            Self::MoveTag => "move_tag",
            Self::ReorderTags => "reorder_tags",
            Self::DeleteTag => "delete_tag",
            Self::RestoreTag => "restore_tag",
            Self::MergeTag => "merge_tag",
            Self::Repair => "repair",
        }
    }

    /// The case with the PHP value `value`.
    #[must_use]
    pub fn from_value(value: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|case| case.as_str() == value)
    }
}

impl std::fmt::Display for TagOperation {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// Where a tag type was defined.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Enum, Helpers)]
#[serde(rename_all = "snake_case")]
#[helpers(translated_labels = "tags::enums.type_source")]
pub enum TypeSource {
    /// Defined in code (`define`).
    Code,
    /// Defined in `TAGS_TYPES`.
    Config,
    /// The default type, defined nowhere else.
    Default,
}

impl TypeSource {
    /// Every case, in declaration order.
    pub const ALL: [Self; 3] = [Self::Code, Self::Config, Self::Default];

    /// The PHP value.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Code => "code",
            Self::Config => "config",
            Self::Default => "default",
        }
    }

    /// The case with the PHP value `value`.
    #[must_use]
    pub fn from_value(value: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|case| case.as_str() == value)
    }
}

impl std::fmt::Display for TypeSource {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// How serious a doctor finding is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Enum, Helpers)]
#[serde(rename_all = "snake_case")]
#[helpers(translated_labels = "tags::enums.finding_severity")]
pub enum FindingSeverity {
    /// Broken: the doctor fails.
    Error,
    /// Worth a look.
    Warning,
}

impl FindingSeverity {
    /// Every case, in declaration order.
    pub const ALL: [Self; 2] = [Self::Error, Self::Warning];

    /// The PHP value.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Error => "error",
            Self::Warning => "warning",
        }
    }

    /// The case with the PHP value `value`.
    #[must_use]
    pub fn from_value(value: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|case| case.as_str() == value)
    }
}

impl std::fmt::Display for FindingSeverity {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.as_str())
    }
}
