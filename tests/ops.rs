//! `tags:doctor`, `tags:repair` and `tags:types`.

// Its host fixtures are integer-keyed: the `uuid-keys` / `ulid-keys` builds run `string_keys.rs`.
#![cfg(not(any(feature = "uuid-keys", feature = "ulid-keys")))]

mod common;

use laravel::db::{self, col, values};
use laravel::model::create;
use laravel::testing::prelude::*;
use serde_json::Value;
use tags_for_rust_laravel::data::RepairOptions;
use tags_for_rust_laravel::{Doctor, Tag, TagChildren, Taggable, TypeTags, tags};

struct Tree {
    genres: TypeTags,
    music: Tag,
    jazz: Tag,
    bebop: Tag,
}

async fn tree() -> laravel::Result<Tree> {
    let tags = tags().await?;
    tags.define("genre", |rules| rules.hierarchical(None).single())?;
    let genres = tags.tag_type("genre")?;
    let music = genres.make("Music").create().await?;
    let jazz = genres.make("Jazz").under(Some(&music)).create().await?;
    let bebop = genres.make("Bebop").under(Some(&jazz)).create().await?;
    Ok(Tree {
        genres,
        music,
        jazz,
        bebop,
    })
}

async fn findings(app: &Application, options: &str) -> Vec<Value> {
    let result = app.command(&format!("tags:doctor --json {options}")).await;
    serde_json::from_str::<Vec<Value>>(result.output().trim())
        .unwrap_or_else(|error| panic!("{error}: {}", result.output()))
}

fn messages(findings: &[Value]) -> String {
    findings
        .iter()
        .filter_map(|finding| finding["message"].as_str())
        .collect::<Vec<_>>()
        .join(" ")
}

fn sections(findings: &[Value]) -> Vec<String> {
    findings
        .iter()
        .filter_map(|finding| finding["section"].as_str().map(str::to_owned))
        .collect()
}

async fn set_count(tag: &Tag, count: i64) -> laravel::Result<()> {
    db::table("tags")
        .filter(col("id").eq(tag.id))
        .update(values! { usage_count: count })
        .await?;
    Ok(())
}

#[laravel::test(app = common::create)]
async fn healthy_data_has_no_findings(app: Application) -> laravel::Result<()> {
    let tree = tree().await?;
    common::article("a").await?.sync_tags(&tree.jazz, Some("genre")).await?;
    app.command("tags:doctor")
        .await
        .assert_successful()
        .assert_error_output_contains("No problems found.");
    assert_eq!(findings(&app, "--counts").await, [] as [serde_json::Value; 0]);
    assert_eq!(
        Doctor.run(true).await?,
        [] as [tags_for_rust_laravel::data::DoctorFinding; 0]
    );
    Ok(())
}

#[laravel::test(app = common::create)]
async fn bad_paths_are_reported_and_repaired(app: Application) -> laravel::Result<()> {
    let tree = tree().await?;
    db::table("tags")
        .filter(col("id").eq(tree.bebop.id))
        .update(values! { path: "/", depth: 1_i64 })
        .await?;
    db::table("tags")
        .filter(col("id").eq(tree.jazz.id))
        .update(values! { depth: 7_i64 })
        .await?;
    let found = findings(&app, "").await;
    assert!(messages(&found).contains("2 tag(s) have a path or depth"), "{found:?}");
    assert_eq!(found[0]["severity"], "error");
    app.command("tags:doctor").await.assert_failed();
    let dry = tags()
        .await?
        .repair(RepairOptions {
            dry_run: true,
            ..RepairOptions::default()
        })
        .await?;
    assert_eq!((dry.paths, dry.dry_run), (2, true));
    assert_eq!(common::fresh(&tree.bebop).await?.depth, 1);
    app.command("tags:repair --paths")
        .await
        .assert_successful()
        .assert_output_contains("paths");
    let bebop = common::fresh(&tree.bebop).await?;
    assert_eq!(
        (bebop.path, bebop.depth),
        (format!("/{}/{}/", tree.music.id, tree.jazz.id), 3)
    );
    assert_eq!(common::fresh(&tree.jazz).await?.depth, 2);
    assert_eq!(findings(&app, "").await, [] as [serde_json::Value; 0]);
    Ok(())
}

#[laravel::test(app = common::create)]
async fn cycles_are_reported_never_placed(app: Application) -> laravel::Result<()> {
    let tree = tree().await?;
    db::table("tags")
        .filter(col("id").eq(tree.music.id))
        .update(values! { parent_id: tree.bebop.id })
        .await?;
    let report = tags()
        .await?
        .repair(RepairOptions {
            scope_keys: false,
            counts: false,
            orphans: false,
            ..RepairOptions::default()
        })
        .await?;
    assert_eq!(report.cycles, 3);
    assert!(!report.is_clean());
    assert!(messages(&findings(&app, "").await).contains("parent cycle"));
    Ok(())
}

#[laravel::test(app = common::create)]
async fn scope_keys_are_repaired_before_paths(app: Application) -> laravel::Result<()> {
    let tree = tree().await?;
    let team = common::team("Acme").await?;
    let genres = tree.genres.within(Some(&common::team_ref(&team)), true);
    let music = genres.make("Rock").create().await?;
    let jazz = genres.make("Punk").under(Some(&music)).create().await?;
    let bebop = genres.make("Hardcore").under(Some(&jazz)).create().await?;
    db::table("tags")
        .filter(col("id").eq(jazz.id))
        .update(values! { scope_key: "wrong" })
        .await?;
    let found = findings(&app, "").await;
    let mut unique = sections(&found);
    unique.dedup();
    assert_eq!(unique, ["scopes"]);
    let report = tags().await?.repair(RepairOptions::default()).await?;
    assert_eq!((report.scope_keys, report.paths), (1, 0));
    assert_eq!(common::fresh(&jazz).await?.depth, 2);
    assert_eq!(common::fresh(&bebop).await?.depth, 3);
    assert_eq!(findings(&app, "").await, [] as [serde_json::Value; 0]);
    Ok(())
}

#[laravel::test(app = common::create)]
async fn counts_orphans_and_trashed_taggings_are_repaired(app: Application) -> laravel::Result<()> {
    let tree = tree().await?;
    let article = common::article("a").await?;
    article.sync_tags(&tree.jazz, Some("genre")).await?;
    set_count(&tree.jazz, 9).await?;
    set_count(&tree.music, 4).await?;
    assert_eq!(findings(&app, "").await, [] as [serde_json::Value; 0]);
    assert!(messages(&findings(&app, "--counts").await).contains("2 tag(s) have a usage count"));
    app.command("tags:repair --counts").await.assert_successful();
    assert_eq!(common::fresh(&tree.jazz).await?.usage_count, 1);
    assert_eq!(common::fresh(&tree.music).await?.usage_count, 0);

    let tag = tags().await?.tag_type("tag")?;
    let live = tag.find_or_create("Live").await?;
    db::table("taggables")
        .insert(vec![
            values! { tag_id: live.id, taggable_type: "Article", taggable_id: 999_i64, type: "tag" },
            values! { tag_id: live.id, taggable_type: "Gone\\Model", taggable_id: 1_i64, type: "tag" },
        ])
        .await?;
    let found = findings(&app, "").await;
    assert!(sections(&found).contains(&"orphans".to_owned()), "{found:?}");
    let dry = tags()
        .await?
        .repair(RepairOptions {
            dry_run: true,
            ..RepairOptions::default()
        })
        .await?;
    assert_eq!(
        (dry.orphans, dry.unresolvable_types.clone()),
        (1, vec!["Gone\\Model".to_owned()])
    );
    app.command("tags:repair --orphans")
        .await
        .assert_successful()
        .assert_error_output_contains("Gone\\Model");

    let pop = tag.find_or_create("Pop").await?;
    article.attach_tags(&pop, None).await?;
    db::table("tags")
        .filter(col("id").eq(pop.id))
        .update(values! { deleted_at: laravel::time::Timestamp::now() })
        .await?;
    let found = findings(&app, "").await;
    assert!(
        messages(&found).contains("1 tagging(s) point at deleted tags"),
        "{found:?}"
    );
    let report = tags()
        .await?
        .repair(RepairOptions {
            paths: false,
            scope_keys: false,
            counts: false,
            ..RepairOptions::default()
        })
        .await?;
    assert_eq!(report.trashed_taggings, 1);
    assert_eq!(common::fresh(&pop).await?.usage_count, 0);
    Ok(())
}

#[laravel::test(app = common::create)]
async fn type_tree_and_limit_problems_are_reported(app: Application) -> laravel::Result<()> {
    let tree = tree().await?;
    let tags = tags().await?;
    tags.define("label", |rules| rules.max(Some(3)))?;
    let article = common::article("a").await?;
    article.attach_tags(["a", "b", "c"], Some("label")).await?;
    tags.extend("label", |rules| rules.max(Some(2)))?;
    tags.extend("lable", |rules| rules)?;
    db::table("tags")
        .filter(col("id").eq(tree.music.id))
        .update(values! { type: "gone" })
        .await?;
    let text = messages(&findings(&app, "").await);
    for expected in [
        "undefined type [gone]",
        "adjusts [lable]",
        "1 model(s) carry more [label] tags than its max of 2",
    ] {
        assert!(text.contains(expected), "{expected}: {text}");
    }
    tree.genres
        .delete(&common::fresh(&tree.jazz).await?, TagChildren::Reparent)
        .await?;
    db::table("tags")
        .filter(col("id").eq(tree.bebop.id))
        .update(values! { parent_id: tree.jazz.id })
        .await?;
    assert!(messages(&findings(&app, "").await).contains("live tag(s) sit under a deleted parent"));
    Ok(())
}

#[laravel::test(app = common::create)]
async fn taggings_outside_their_scope_are_reported(app: Application) -> laravel::Result<()> {
    let _ = tree().await?;
    let acme = common::team("Acme").await?;
    let globex = common::team("Globex").await?;
    let scoped = common::scoped_article("s", Some(&acme)).await?;
    scoped.attach_tags("Ours", None).await?;
    db::table("articles")
        .filter(col("id").eq(scoped.id))
        .update(values! { team_id: globex.id })
        .await?;
    let found = findings(&app, "").await;
    assert!(
        messages(&found).contains("1 tagging(s) sit outside their model's current scope"),
        "{found:?}"
    );
    Ok(())
}

fn without_auth() -> Application {
    common::create_with(&[("TAGS_ROUTES_AUTH", "false"), ("TRANSLATABLE_FALLBACK_LOCALE", "de")])
}

#[laravel::test(app = without_auth)]
async fn an_unguarded_api_and_a_foreign_fallback_are_warnings(app: Application) -> laravel::Result<()> {
    let found = findings(&app, "").await;
    assert_eq!(sections(&found), ["locales", "routes"]);
    assert!(found.iter().all(|finding| finding["severity"] == "warning"));
    app.command("tags:doctor")
        .await
        .assert_successful()
        .assert_output_contains("routes");
    Ok(())
}

#[laravel::test(app = common::create)]
async fn the_types_command_lists_every_type(app: Application) -> laravel::Result<()> {
    let tags = tags().await?;
    tags.define("genre", |rules| rules.hierarchical(Some(9)).single().label("Genres"))?;
    tags.extend("genre", |rules| rules.private(true))?;
    let result = app.command("tags:types --json").await;
    result.assert_successful();
    let listed: Vec<Value> = serde_json::from_str(result.output().trim()).unwrap_or_default();
    assert_eq!(listed.len(), 2);
    assert_eq!(listed[0]["name"], "genre");
    assert_eq!(listed[0]["hierarchy"], "tree, depth 5 (clamped from 9)");
    assert_eq!(listed[0]["api"], "private");
    assert_eq!(listed[1]["source"], "default");
    app.command("tags:types")
        .await
        .assert_successful()
        .assert_output_contains("Genres")
        .assert_output_contains("free-form");
    app.command("tags:repair --dry-run --type=genre")
        .await
        .assert_successful()
        .assert_output_contains("Would fix");
    let _ = create!(common::Note { body: "x" }).await?;
    Ok(())
}

#[laravel::test(app = common::create)]
async fn a_missing_slug_index_points_at_a_command_that_creates_it(app: Application) -> laravel::Result<()> {
    let index = sluggable_for_rust_laravel::index_name("tags", "slug", Some("sk"));
    let connection = laravel::db::default_connection()?;
    let statement = if connection.driver() == laravel::db::Driver::MySql {
        format!("DROP INDEX {index} ON tags")
    } else {
        format!("DROP INDEX {index}")
    };
    connection
        .query(laravel::db::sqlx::AssertSqlSafe(statement))
        .unprepared()
        .await?;
    let found = findings(&app, "").await;
    assert!(messages(&found).contains("run tags:indexes"), "{}", messages(&found));
    app.command("tags:indexes --dry-run").await.assert_successful();
    assert!(messages(&findings(&app, "").await).contains("tags:indexes"));
    app.command("tags:indexes").await.assert_successful();
    assert!(!messages(&findings(&app, "").await).contains("slug index"));
    Ok(())
}
