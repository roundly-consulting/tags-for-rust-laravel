use laravel::model::{Faker, IntoCreate, create, factory, model};
use laravel::time::Timestamp;

/// One row per tree (`type` + scope): every tree write locks it first, so concurrent writes to
/// one tree queue up instead of computing paths and positions from stale rows (`tag_locks`).
#[model(table = "tag_locks")]
pub struct TagLock {
    /// The key.
    pub id: i64,
    /// The tag type.
    #[column("type")]
    #[serde(rename = "type")]
    pub tag_type: String,
    /// The scope key (`''` for global tags).
    pub scope_key: String,
    /// When the row was created.
    pub created_at: Option<Timestamp>,
    /// When it last changed.
    pub updated_at: Option<Timestamp>,
}

/// Builds tree locks: a global `tag` tree.
#[factory(TagLock)]
pub struct TagLockFactory;

impl TagLockFactory {
    fn definition(_fake: &mut Faker) -> impl IntoCreate<TagLock> {
        create!(TagLock {
            tag_type: "tag",
            scope_key: "",
        })
    }
}
