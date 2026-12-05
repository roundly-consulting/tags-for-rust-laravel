//! Tree locks (the PHP twin's `TreeLock` and `LockedRow`): one `tag_locks` row per tree, locked
//! before any write that computes paths or positions, plus row locks on the tags a write reads.

use laravel::db::{self, Driver, col, values};

use crate::error::TagsError;
use crate::keys::TagId;
use crate::models::Tag;
use crate::support::now;

/// How many keys one lock query names.
const CHUNK: usize = 1000;

/// Locks the tree of `tag_type` in `scope_key`, creating its row on first use.
pub(crate) async fn lock(tag_type: &str, scope_key: &str) -> Result<(), TagsError> {
    let find = || {
        db::table("tag_locks")
            .filter(col("type").eq(tag_type))
            .filter(col("scope_key").eq(scope_key))
            .lock_for_update()
    };
    if find().exists().await? {
        return Ok(());
    }
    let stamp = now();
    let row = values! { type: tag_type, scope_key: scope_key, created_at: stamp, updated_at: stamp };
    if upserts(db::default_connection()?.driver()) {
        db::table("tag_locks")
            .upsert([row], ["type", "scope_key"], ["type"])
            .await?;
    } else {
        db::table("tag_locks").insert_or_ignore([row]).await?;
    }
    if find().exists().await? {
        Ok(())
    } else {
        Err(TagsError::not_found())
    }
}

/// Whether the first lock row is written with an upsert: on MySQL and MariaDB, where `INSERT
/// IGNORE` takes a shared lock that two first writers both upgrade into a deadlock (the PHP
/// `LockedRow`).
fn upserts(driver: Driver) -> bool {
    matches!(driver, Driver::MySql | Driver::MariaDb)
}

/// Locks the tag rows `keys` (trashed included) in key order, in chunks, and returns them sorted
/// and unique (the PHP `Taggings::lockTags`).
pub(crate) async fn lock_tags(keys: impl IntoIterator<Item = TagId>) -> Result<Vec<TagId>, TagsError> {
    let mut sorted: Vec<TagId> = keys.into_iter().collect();
    sorted.sort_unstable();
    sorted.dedup();
    for chunk in sorted.chunks(CHUNK) {
        db::table("tags")
            .select(["id"])
            .filter(col("id").is_in(chunk.to_vec()))
            .order_by("id")
            .lock_for_update()
            .pluck::<TagId>("id")
            .await?;
    }
    Ok(sorted)
}

/// The deepest depth among the live descendants of `tag` (the PHP `TreeLock::max` over
/// `descendantsOf`), locking them when the caller had a transaction open.
pub(crate) async fn deepest_below(tag: &Tag, nested: bool) -> Result<Option<i64>, TagsError> {
    let query = Tag::query()
        .filter(Tag::live())
        .filter(descendants_of(tag))
        .order_by(Tag::depth.desc());
    let query = if nested { query.lock_for_update() } else { query };
    Ok(query.first().await?.map(|deepest| deepest.depth))
}

/// The rows below `tag` in its tree (same type and scope, the path under it).
pub(crate) fn descendants_of(tag: &Tag) -> db::Condition {
    col("tags.type").eq(tag.tag_type.as_str())
        & col("tags.scope_key").eq(tag.scope_key.as_str())
        & col("tags.path").starts_with(crate::support::path::subtree_prefix(tag))
}

/// Re-reads the tag `key` (trashed included), locked when the caller had a transaction open.
pub(crate) async fn read(key: &TagId, nested: bool) -> Result<Option<Tag>, TagsError> {
    let query = Tag::query().filter(Tag::id.eq(*key));
    let query = if nested { query.lock_for_update() } else { query };
    Ok(query.first().await?)
}

/// Re-reads the live tag `key`, locked when the caller had a transaction open.
pub(crate) async fn read_live(key: &TagId, nested: bool) -> Result<Option<Tag>, TagsError> {
    let query = Tag::query().filter(Tag::live()).filter(Tag::id.eq(*key));
    let query = if nested { query.lock_for_update() } else { query };
    Ok(query.first().await?)
}

/// The keys of every row below `tag` (trashed included).
pub(crate) async fn subtree_keys(tag: &Tag) -> Result<Vec<TagId>, TagsError> {
    Ok(Tag::query().filter(descendants_of(tag)).pluck(Tag::id).await?)
}

/// The keys of every live row below `tag` (the PHP `TagScopes::keys`, soft-delete scoped).
pub(crate) async fn live_subtree_keys(tag: &Tag) -> Result<Vec<TagId>, TagsError> {
    Ok(Tag::query()
        .filter(Tag::live())
        .filter(descendants_of(tag))
        .pluck(Tag::id)
        .await?)
}

/// The live children of `tag`, by position then key, locked when nested.
pub(crate) async fn children(tag: &Tag, nested: bool) -> Result<Vec<Tag>, TagsError> {
    let query = Tag::query()
        .filter(Tag::live())
        .filter(Tag::parent_id.eq(Some(tag.id)))
        .order_by(Tag::position)
        .order_by(Tag::id);
    let query = if nested { query.lock_for_update() } else { query };
    Ok(query.get().await?)
}

/// The live descendants of `tag`, by key, locked when nested.
pub(crate) async fn descendants(tag: &Tag, nested: bool) -> Result<Vec<Tag>, TagsError> {
    let query = Tag::query()
        .filter(Tag::live())
        .filter(descendants_of(tag))
        .order_by(Tag::id);
    let query = if nested { query.lock_for_update() } else { query };
    Ok(query.get().await?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mysql_and_mariadb_write_the_first_lock_row_with_an_upsert() {
        assert!(upserts(Driver::MySql));
        assert!(upserts(Driver::MariaDb));
        assert!(!upserts(Driver::Postgres));
        assert!(!upserts(Driver::Sqlite));
    }
}
