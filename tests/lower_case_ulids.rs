//! Q28: tag ULIDs are bound and stored lower case, as PHP's `HasUlids` stores them, so tag keys,
//! paths and the keyset walks over them match the rows the PHP twin writes (the `ulid-ids` build).

#![cfg(all(feature = "ulid-ids", not(any(feature = "uuid-keys", feature = "ulid-keys"))))]

mod common;

use std::time::Duration;

use laravel::db;
use laravel::testing::prelude::*;
use tags_for_rust_laravel::data::RepairOptions;
use tags_for_rust_laravel::{TagsError, tags};

fn lower(keys: &[String]) -> bool {
    keys.iter().all(|key| *key == key.to_lowercase())
}

/// The walk finishes: the cursor moves past each lower-case key.
async fn walks<T: std::fmt::Debug>(walk: impl std::future::Future<Output = Result<T, TagsError>>) -> T {
    let Ok(walked) = tokio::time::timeout(Duration::from_secs(30), walk).await else {
        panic!("it repeated a page forever");
    };
    walked.unwrap_or_else(|error| panic!("the walk must finish: {error}"))
}

async fn two_tags() -> laravel::Result<()> {
    let tags = tags().await?;
    tags.define("color", |rules| rules)?;
    let colors = tags.tag_type("color")?;
    for name in ["Red", "Blue"] {
        colors.make(name).create().await?;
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
async fn tag_keys_and_paths_are_stored_lower_case(app: Application) -> laravel::Result<()> {
    let _ = &app;
    let tags = tags().await?;
    tags.define("genre", |rules| rules.hierarchical(Some(4)).single())?;
    let genres = tags.tag_type("genre")?;
    let music = genres.make("Music").create().await?;
    genres.make("Rock").under(Some(&music)).create().await?;
    let ids: Vec<String> = db::table("tags").select(["id"]).pluck("id").await?;
    assert!(ids.len() == 2 && lower(&ids), "{ids:?}");
    let paths: Vec<String> = db::table("tags").select(["path"]).pluck("path").await?;
    assert!(lower(&paths), "{paths:?}");
    let parents: Vec<String> = db::table("tags")
        .filter(db::col("parent_id").is_not_null())
        .select(["parent_id"])
        .pluck("parent_id")
        .await?;
    assert_eq!(parents, vec![music.key_text().to_lowercase()]);
    Ok(())
}

#[laravel::test(app = common::create)]
async fn repairing_scope_keys_walks_every_row(app: Application) -> laravel::Result<()> {
    let _ = &app;
    two_tags().await?;
    let tags = tags().await?;
    walks(tags.repair(only(|options| options.scope_keys = true))).await;
    Ok(())
}

#[laravel::test(app = common::create)]
async fn recounting_walks_every_row(app: Application) -> laravel::Result<()> {
    let _ = &app;
    two_tags().await?;
    let tags = tags().await?;
    walks(tags.repair(only(|options| options.counts = true))).await;
    Ok(())
}

#[laravel::test(app = common::create)]
async fn rewriting_a_moved_subtree_walks_every_row(app: Application) -> laravel::Result<()> {
    let _ = &app;
    let tags = tags().await?;
    tags.define("genre", |rules| rules.hierarchical(Some(4)).single())?;
    let genres = tags.tag_type("genre")?;
    let music = genres.make("Music").create().await?;
    let rock = genres.make("Rock").create().await?;
    for name in ["Punk", "Ska"] {
        genres.make(name).under(Some(&rock)).create().await?;
    }
    walks(genres.move_to(&rock, Some(&music), None)).await;
    let prefix = format!("/{}/{}/", music.key_text(), rock.key_text());
    let moved: Vec<String> = db::table("tags")
        .filter(db::col("parent_id").eq(rock.id))
        .select(["path"])
        .pluck("path")
        .await?;
    assert_eq!(moved, vec![prefix.clone(), prefix]);
    Ok(())
}
