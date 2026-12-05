//! One row per tree (type + scope): the mutex every tree write locks first.

use laravel::db::AnyTransaction;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("tag_locks", |table| {
            table.id();
            table.string("type").length(64);
            table.string("scope_key").length(300);
            table.timestamps();
            table.unique(["type", "scope_key"]).name("tag_locks_unique");
        })
        .await
}
