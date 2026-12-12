//! One row per tag on a record: the pivot the tags API reads and writes.

use laravel::db::AnyTransaction;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("taggables", |table| {
            #[cfg(not(any(feature = "ulid-ids", feature = "uuid-ids")))]
            table.big_integer("tag_id").unsigned();
            #[cfg(feature = "ulid-ids")]
            table.ulid("tag_id");
            #[cfg(feature = "uuid-ids")]
            table.uuid("tag_id");
            table.string("taggable_type");
            // `TAGS_KEY_TYPE`: the `uuid-keys` / `ulid-keys` feature picks the taggable key column.
            #[cfg(not(any(feature = "ulid-keys", feature = "uuid-keys")))]
            table.big_integer("taggable_id").unsigned();
            #[cfg(feature = "uuid-keys")]
            table.uuid("taggable_id");
            #[cfg(feature = "ulid-keys")]
            table.ulid("taggable_id");
            table.index(["taggable_type", "taggable_id"]);
            table.string("type").length(64);
            table.timestamp("created_at").nullable();
            table
                .unique(["tag_id", "taggable_type", "taggable_id"])
                .name("taggables_unique");
            table
                .index(["taggable_type", "taggable_id", "type"])
                .name("taggables_type_index");
            table.foreign(["tag_id"]).references("tags", ["id"]).cascade_on_delete();
        })
        .await
}
