//! Host tables for the suite: users, teams (a scope), articles (taggable, soft deletes), the README's concerts and notes.

use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("users", |table| {
            table.id();
            table.string("name");
            table.boolean("is_admin").default("0");
            table.big_integer("team_id").nullable();
            table.string("password").default("");
            table.string("remember_token").nullable();
            table.timestamps();
        })
        .await?;
    tx.schema()
        .create("teams", |table| {
            table.id();
            table.string("name");
            table.timestamps();
            table.soft_deletes();
        })
        .await?;
    tx.schema()
        .create("articles", |table| {
            table.id();
            table.string("title").default("");
            table.big_integer("team_id").nullable();
            table.boolean("listed").default("1");
            table.timestamps();
            table.soft_deletes();
        })
        .await?;
    tx.schema()
        .create("concerts", |table| {
            table.id();
            table.string("title").default("");
            table.timestamps();
        })
        .await?;
    tx.schema()
        .create("notes", |table| {
            table.id();
            table.string("body").default("");
            table.timestamps();
            table.timestamp("removed_at").nullable();
        })
        .await
}
