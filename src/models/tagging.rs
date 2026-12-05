use laravel::db;
use laravel::time::Timestamp;
use package_toolkit_for_rust_laravel::reference::{ModelRef, RefKey};

use crate::keys::TagId;

/// One tag on one record (`taggables`). The table has no key of its own, so it is read with the
/// query builder rather than as a model; the package writes it, never the host.
#[derive(Debug, Clone, PartialEq, Eq, db::FromRow)]
pub struct Tagging {
    /// The tag.
    pub tag_id: TagId,
    /// The record's morph name.
    pub taggable_type: String,
    /// The record's key.
    pub taggable_id: i64,
    /// The tag's type, copied from the tag.
    #[db(rename = "type")]
    pub tag_type: String,
    /// When the tag was attached.
    pub created_at: Option<Timestamp>,
}

impl Tagging {
    /// The tagged record.
    pub fn taggable(&self) -> ModelRef {
        ModelRef::new(self.taggable_type.clone(), RefKey::Int(self.taggable_id))
    }
}
