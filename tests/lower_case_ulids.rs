//! Laravel Rust binds a ULID upper case and PHP's `HasUlids` stores it lower case, so a keyset walk
//! (`where id > last`) over lower-case tag keys never moves its cursor. Each walk stops with an
//! error instead of repeating a page forever (the `ulid-ids` build).

#![cfg(all(feature = "ulid-ids", not(any(feature = "uuid-keys", feature = "ulid-keys"))))]

mod common;

use std::time::Duration;

use laravel::db::{self, col, values};
use laravel::testing::prelude::*;
use tags_for_rust_laravel::data::RepairOptions;
use tags_for_rust_laravel::{Tag, TagsError, tags};

/// Re-keys `tag` in lower case, as PHP stores it.
async fn lower(tag: &Tag) -> laravel::Result<()> {
    db::table("tags")
        .filter(col("id").eq(tag.id))
        .update(values! { id: tag.id.to_string().to_ascii_lowercase() })
        .await?;
    Ok(())
}

async fn stops<T: std::fmt::Debug>(walk: impl std::future::Future<Output = Result<T, TagsError>>) {
    let walked = tokio::time::timeout(Duration::from_secs(30), walk).await;
    let Ok(walked) = walked else {
        panic!("it repeated a page forever");
    };
    // SQLite compares bytes: every lower-case key sorts after the upper-case cursor, so the walk
    // must stop with an error. PostgreSQL's default collation orders letters case-insensitively,
    // so there it may finish.
    if std::env::var("DB_CONNECTION").map_or(true, |connection| connection == "sqlite") {
        let Err(error) = walked else {
            panic!("the walk must stop with an error, got {walked:?}");
        };
        assert!(error.to_string().contains("did not move past"), "{error}");
    }
}

async fn two_lower_case_tags() -> laravel::Result<()> {
    let tags = tags().await?;
    tags.define("color", |rules| rules)?;
    let colors = tags.tag_type("color")?;
    for name in ["Red", "Blue"] {
        lower(&colors.make(name).create().await?).await?;
    }
    Ok(())
}

fn only(pick: impl FnOnce(&mut RepairOptions)) -> RepairOptions {
    let mut options = RepairOptions {
        paths: false,
        scope_keys: false,
        counts: false,
        orphans: false,
        tag_type: None,
        dry_run: true,
    };
    pick(&mut options);
    options
}

#[laravel::test(app = common::create)]
async fn repairing_scope_keys_stops(app: Application) -> laravel::Result<()> {
    let _ = &app;
    two_lower_case_tags().await?;
    let tags = tags().await?;
    stops(tags.repair(only(|options| options.scope_keys = true))).await;
    Ok(())
}

#[laravel::test(app = common::create)]
async fn recounting_stops(app: Application) -> laravel::Result<()> {
    let _ = &app;
    two_lower_case_tags().await?;
    let tags = tags().await?;
    stops(tags.repair(only(|options| options.counts = true))).await;
    Ok(())
}

#[laravel::test(app = common::create)]
async fn rewriting_a_moved_subtree_stops(app: Application) -> laravel::Result<()> {
    let _ = &app;
    let tags = tags().await?;
    tags.define("genre", |rules| rules.hierarchical(Some(4)).single())?;
    let genres = tags.tag_type("genre")?;
    let music = genres.make("Music").create().await?;
    let rock = genres.make("Rock").create().await?;
    for name in ["Punk", "Ska"] {
        lower(&genres.make(name).under(Some(&rock)).create().await?).await?;
    }
    stops(genres.move_to(&rock, Some(&music), None)).await;
    Ok(())
}
