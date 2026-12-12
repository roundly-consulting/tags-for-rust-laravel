//! Host tables keyed by UUID or ULID for `string_keys.rs`: users (integer, the API's actors),
//! teams (a scope) and articles (taggable, soft deletes, scoped by their team).

use laravel::db::AnyTransaction;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("users", |table| {
            table.id();
            table.string("name");
            table.boolean("is_admin").default("0");
            table.string("password").default("");
            table.string("remember_token").nullable();
            table.timestamps();
        })
        .await?;
    tx.schema()
        .create("teams", |table| {
            #[cfg(feature = "uuid-keys")]
            table.uuid("id").primary();
            #[cfg(feature = "ulid-keys")]
            table.ulid("id").primary();
            table.string("name");
            table.timestamps();
            table.soft_deletes();
        })
        .await?;
    tx.schema()
        .create("articles", |table| {
            #[cfg(feature = "uuid-keys")]
            {
                table.uuid("id").primary();
                table.uuid("team_id").nullable();
            }
            #[cfg(feature = "ulid-keys")]
            {
                table.ulid("id").primary();
                table.ulid("team_id").nullable();
            }
            table.string("title").default("");
            table.timestamps();
            table.soft_deletes();
        })
        .await
}
