//! The building blocks every action shares (the PHP twin's `Support` namespace).

pub(crate) mod drafts;
pub(crate) mod lookup;
pub mod path;
pub(crate) mod resolve;
pub mod scope_key;
pub(crate) mod slugs;
pub(crate) mod store;
pub(crate) mod taggings;
pub(crate) mod tree_lock;
pub(crate) mod tx;

use laravel::context::Context;
use laravel::time::Timestamp;

/// The current moment: the framework clock (so a test's frozen time applies), or the system
/// clock outside an application.
pub(crate) fn now() -> Timestamp {
    if Context::current().is_some() {
        laravel::now().timestamp()
    } else {
        Timestamp::now()
    }
}

/// Soft-deletes `tag` the way Laravel's `SoftDeletes` does: `deleted_at` and `updated_at` set to
/// now, without the model's events.
pub(crate) async fn soft_delete(tag: &mut crate::models::Tag) -> Result<(), crate::error::TagsError> {
    use laravel::db::{self, col, values};
    let stamp = now();
    db::table("tags")
        .filter(col("id").eq(tag.id))
        .update(values! { deleted_at: stamp, updated_at: stamp })
        .await?;
    tag.deleted_at = Some(stamp);
    tag.updated_at = Some(stamp);
    Ok(())
}
