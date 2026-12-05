//! The tags: typed, optionally scoped to an owner, in a materialised-path tree, with per-locale
//! names, descriptions and slugs. One unique index per supported locale binds a slug within its
//! type and scope, trashed rows included.

use laravel::db::AnyTransaction;
use laravel::db::sqlx::AssertSqlSafe;
use sluggable_for_rust_laravel::{Engine, SlugIndexSpec, SlugStorage, plan};

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("tags", |table| {
            // The table's own key (`TAGS_PRIMARY_KEY_TYPE`), chosen by the crate features.
            #[cfg(not(any(feature = "ulid-ids", feature = "uuid-ids")))]
            table.id();
            #[cfg(feature = "ulid-ids")]
            table.ulid("id").primary();
            #[cfg(feature = "uuid-ids")]
            table.uuid("id").primary();
            table.string("type").length(64);
            // The owner of a scoped tag. scope_key mirrors it as one NOT NULL string ('' for a
            // global tag), so the unique slug indexes bind global tags too: NULLs never collide.
            table.string("scope_type").nullable();
            table.big_integer("scope_id").unsigned().nullable();
            table.index(["scope_type", "scope_id"]);
            table.string("scope_key").length(300).default("");
            #[cfg(not(any(feature = "ulid-ids", feature = "uuid-ids")))]
            table.big_integer("parent_id").unsigned().nullable().index();
            #[cfg(feature = "ulid-ids")]
            table.ulid("parent_id").nullable().index();
            #[cfg(feature = "uuid-ids")]
            table.uuid("parent_id").nullable().index();
            table.string("path").length(360).default("/");
            table.tiny_integer("depth").unsigned().default("1");
            table.integer("position").unsigned().default("0");
            table.json("name");
            table.json("description").nullable();
            table.json("slug").nullable();
            table.string("color").length(7).nullable();
            table.string("icon").length(64).nullable();
            table.big_integer("usage_count").unsigned().default("0");
            table.timestamps();
            table.soft_deletes();
            table
                .index(["type", "scope_key", "parent_id", "position"])
                .name("tags_children_index");
            table.index(["type", "scope_key", "path"]).name("tags_path_index");
            table.index(["type", "scope_key", "usage_count"]).name("tags_usage_index");
            table.foreign(["parent_id"]).references("tags", ["id"]).restrict_on_delete();
        })
        .await?;

    // One unique index per supported locale over (type, scope_key, slug->locale), trashed rows
    // included. A later locale's index comes from `sluggable:indexes`.
    let spec = SlugIndexSpec {
        table: "tags".to_owned(),
        column: "slug".to_owned(),
        storage: SlugStorage::LocaleMap,
        scope: vec!["type".to_owned(), "scope_key".to_owned()],
        include_trashed: true,
        locales: crate::names::locales(),
        deleted_at: "deleted_at".to_owned(),
        max_length: crate::config::TagsConfig::current().slug_max(),
        connection: None,
    };
    let planned = plan(&spec, Engine::of(tx.driver())).map_err(laravel::Error::from)?;
    for index in planned {
        for statement in index.statements {
            tx.query(AssertSqlSafe(statement)).unprepared().await?;
        }
    }
    Ok(())
}
