//! Suggest, popular, the query scopes, the query-builder filter and the validation rule.

// Its host fixtures are integer-keyed: the `uuid-keys` / `ulid-keys` builds run `string_keys.rs`.
#![cfg(not(any(feature = "uuid-keys", feature = "ulid-keys")))]

mod common;

use common::{Article, Note};
use laravel::db::col;
use laravel::http::Request;
use laravel::model::create;
use laravel::testing::prelude::*;
use query_builder_for_rust_laravel::QueryBuilder;
use serde_json::json;
use tags_for_rust_laravel::{
    HostColumns, PopularOn, TagFilter, Taggable, TaggableRef, TagsFilter, TagsRule, scopes, tags,
};

async fn use_tag(slug: &str, count: usize) -> laravel::Result<()> {
    for _ in 0..count {
        common::article("x").await?.attach_tags(slug, None).await?;
    }
    Ok(())
}

#[laravel::test(app = common::create)]
async fn suggest_ranks_prefix_matches_first_in_every_locale(app: Application) -> laravel::Result<()> {
    let _ = &app;
    let tag = tags().await?.tag_type("tag")?;
    tag.make("Rock").create().await?;
    tag.make("Rockabilly").create().await?;
    tag.make("Punk rock").create().await?;
    use_tag("rockabilly", 2).await?;
    use_tag("punk-rock", 5).await?;
    assert_eq!(
        common::slugs(&tag.suggest("roc", None).await?),
        ["rockabilly", "rock", "punk-rock"]
    );
    tag.make([("en", "Music"), ("sk", "Hudba")]).create().await?;
    for term in ["hud", "MUS", "udb"] {
        assert_eq!(common::slugs(&tag.suggest(term, None).await?), ["music"], "{term}");
    }
    tag.make("100% cotton").create().await?;
    tag.make("1000 things").create().await?;
    tag.make("a_b").create().await?;
    tag.make("axb").create().await?;
    let mut found = common::names(&tag.suggest("100%", None).await?);
    // Equal ranks fall back to the key; v7 UUIDs minted in one millisecond have no order.
    if cfg!(feature = "uuid-ids") {
        found.sort();
    }
    assert_eq!(found, ["100% cotton", "1000 things"]);
    assert_eq!(common::names(&tag.suggest("0%", None).await?), ["100% cotton"]);
    assert_eq!(common::names(&tag.suggest("_b", None).await?), ["a_b"]);
    assert_eq!(
        tag.suggest("  !!! ", None).await?,
        [] as [tags_for_rust_laravel::Tag; 0]
    );
    Ok(())
}

#[laravel::test(app = common::create)]
async fn suggest_is_scope_aware_and_capped(app: Application) -> laravel::Result<()> {
    let _ = &app;
    let tag = tags().await?.tag_type("tag")?;
    let acme = common::team("Acme").await?;
    let globex = common::team("Globex").await?;
    tag.make("Printer").create().await?;
    tag.within(Some(&common::team_ref(&acme)), true)
        .make("Printhead")
        .create()
        .await?;
    tag.within(Some(&common::team_ref(&globex)), true)
        .make("Printing press")
        .create()
        .await?;
    assert_eq!(common::names(&tag.suggest("print", None).await?), ["Printer"]);
    let mut both = common::names(
        &tag.within(Some(&common::team_ref(&acme)), true)
            .suggest("print", None)
            .await?,
    );
    both.sort();
    assert_eq!(both, ["Printer", "Printhead"]);
    assert_eq!(
        common::names(
            &tag.within(Some(&common::team_ref(&acme)), false)
                .suggest("print", None)
                .await?
        ),
        ["Printhead"]
    );
    for index in 1..=60 {
        tag.make(format!("Item {index}").as_str()).create().await?;
    }
    assert_eq!(tag.suggest("item", None).await?.len(), 10);
    assert_eq!(tag.suggest("item", Some(5)).await?.len(), 5);
    assert_eq!(tag.suggest("item", Some(500)).await?.len(), 50);
    assert_eq!(tag.suggest("item", Some(0)).await?.len(), 1);
    Ok(())
}

#[laravel::test(app = common::create)]
async fn popular_orders_by_usage_or_by_live_records(app: Application) -> laravel::Result<()> {
    let _ = &app;
    let tag = tags().await?.tag_type("tag")?;
    tag.make("Unused").create().await?;
    use_tag("a", 1).await?;
    use_tag("b", 3).await?;
    use_tag("c", 2).await?;
    assert_eq!(common::slugs(&tag.popular(None, None).await?), ["b", "c", "a"]);
    assert_eq!(common::slugs(&tag.popular(Some(2), None).await?), ["b", "c"]);
    create!(Note { body: "x" }).await?.attach_tags("d", None).await?;
    create!(Note { body: "y" }).await?.attach_tags("d", None).await?;
    assert_eq!(
        common::slugs(&tag.popular(None, Some(&PopularOn::of::<Note>())).await?),
        ["d"]
    );
    create!(Article {
        title: "listed",
        listed: true
    })
    .await?
    .attach_tags(["public", "both"], None)
    .await?;
    create!(Article {
        title: "hidden",
        listed: false
    })
    .await?
    .attach_tags(["secret", "both"], None)
    .await?;
    let listed = PopularOn::of::<Article>().filter(col("articles.listed").eq(true));
    let mut found = common::slugs(&tag.popular(None, Some(&listed)).await?);
    found.sort();
    assert_eq!(found, ["a", "b", "both", "c", "public"]);

    // A filtered count goes through the model's own query, as PHP's `$taggable->newQuery()`:
    // trashed records neither count nor make a tag appear.
    let trashed = create!(Article {
        title: "trashed",
        listed: true
    })
    .await?;
    trashed.attach_tags(["gone"], None).await?;
    laravel::db::table("articles")
        .filter(col("id").eq(trashed.id))
        .update(laravel::db::values! { deleted_at: laravel::now().timestamp() })
        .await?;
    let mut found = common::slugs(&tag.popular(None, Some(&listed)).await?);
    found.sort();
    assert_eq!(found, ["a", "b", "both", "c", "public"]);
    let counted = tag.popular_with_counts(None, &listed).await?;
    assert!(
        counted
            .iter()
            .all(|popular| popular.tag.slug_text().as_deref() != Some("gone"))
    );

    // Q25: the model says which column trashes it (`SoftDeletable::DELETED_AT`), whatever its name.
    let removed = create!(Note { body: "removed" }).await?;
    removed.attach_tags(["removed"], None).await?;
    laravel::db::table("notes")
        .filter(col("id").eq(removed.id))
        .update(laravel::db::values! { removed_at: laravel::now().timestamp() })
        .await?;
    let notes = PopularOn::of::<Note>().filter(col("notes.body").is_not_null());
    assert_eq!(common::slugs(&tag.popular(None, Some(&notes)).await?), ["d"]);
    Ok(())
}

#[laravel::test(app = common::create)]
async fn scopes_match_any_all_and_none(app: Application) -> laravel::Result<()> {
    let _ = &app;
    let tags = common::define_types().await?;
    let genre = tags.tag_type("genre")?;
    let music = genre.make("Music").create().await?;
    let jazz = genre.make("Jazz").under(Some(&music)).create().await?;
    let one = common::article("one").await?;
    let two = common::article("two").await?;
    let three = common::article("three").await?;
    one.sync_tags(&jazz, Some("genre")).await?;
    one.attach_tags(["live", "outdoor"], Some("label")).await?;
    two.attach_tags(["live"], Some("label")).await?;
    let host = HostColumns::of::<Article>();
    let ids = |found: Vec<Article>| found.iter().map(|article| article.id).collect::<Vec<_>>();
    let query = |condition| Article::query().filter(condition).order_by(Article::id).get();

    let under_music = TagFilter::new(["music"]).of_type("genre");
    assert_eq!(
        ids(query(scopes::any(&host, &under_music).await?).await?),
        [] as [i64; 0]
    );
    let descendants = under_music.clone().with_descendants();
    assert_eq!(ids(query(scopes::any(&host, &descendants).await?).await?), [one.id]);
    let both = TagFilter::new(["live", "outdoor"]).of_type("label");
    assert_eq!(ids(query(scopes::all(&host, &both).await?).await?), [one.id]);
    assert_eq!(ids(query(scopes::any(&host, &both).await?).await?), [one.id, two.id]);
    assert_eq!(ids(query(scopes::none(&host, &both).await?).await?), [three.id]);
    assert_eq!(
        ids(query(scopes::of_type(&host, "label").await?).await?),
        [one.id, two.id]
    );
    let unknown = TagFilter::new(["nothing"]).of_type("label");
    assert_eq!(ids(query(scopes::any(&host, &unknown).await?).await?), [] as [i64; 0]);
    assert_eq!(ids(query(scopes::all(&host, &unknown).await?).await?), [] as [i64; 0]);
    assert_eq!(ids(query(scopes::none(&host, &unknown).await?).await?).len(), 3);
    let by_id = TagFilter::new([jazz.id]).of_type("genre").by_id();
    assert_eq!(ids(query(scopes::any(&host, &by_id).await?).await?), [one.id]);
    Ok(())
}

fn request(uri: &str) -> Request {
    Request::from_http(
        laravel::axum::http::Request::builder()
            .uri(uri)
            .body(laravel::axum::body::Body::empty())
            .unwrap_or_default(),
    )
}

#[laravel::test(app = common::create)]
async fn the_filter_plugs_into_the_query_builder(app: Application) -> laravel::Result<()> {
    let _ = &app;
    let tags = common::define_types().await?;
    let genre = tags.tag_type("genre")?;
    let music = genre.make("Music").create().await?;
    let jazz = genre.make("Jazz").under(Some(&music)).create().await?;
    let one = common::article("one").await?;
    let two = common::article("two").await?;
    one.sync_tags(&jazz, Some("genre")).await?;
    two.attach_tags("live", Some("label")).await?;
    let run = async |uri: &str, filter: TagsFilter, name: &str| -> laravel::Result<Vec<i64>> {
        let request = request(uri);
        let allowed = filter.resolve::<Article>(name, &request).await?;
        let found = QueryBuilder::new(Article::query().order_by(Article::id), &request)
            .allowed_filters([allowed])
            .build()?
            .get()
            .await?;
        Ok(found.iter().map(|article| article.id).collect())
    };
    let genres = TagsFilter::any("genre").with_descendants();
    assert_eq!(
        run("/articles?filter[genre]=music", genres.clone(), "genre").await?,
        [one.id]
    );
    assert_eq!(run("/articles", genres, "genre").await?, [one.id, two.id]);
    assert_eq!(
        run("/articles?filter[label]=live", TagsFilter::all("label"), "label").await?,
        [two.id]
    );
    assert_eq!(
        run("/articles?filter[label]=live", TagsFilter::none("label"), "label").await?,
        [one.id]
    );
    let by_key = format!("/articles?filter[genre]={}", jazz.id);
    assert_eq!(
        run(&by_key, TagsFilter::any("genre").by_id().within(None), "genre").await?,
        [one.id]
    );
    Ok(())
}

#[laravel::test(app = common::create)]
async fn the_rule_checks_tag_input(app: Application) -> laravel::Result<()> {
    let _ = &app;
    let tags = common::define_types().await?;
    tags.tag_type("genre")?.make("Jazz").create().await?;
    let article = common::article("a").await?;
    let genres = TagsRule::of("genre").taggable(TaggableRef::of(&article)?);
    assert_eq!(genres.check(&json!(["jazz"])).await?, None);
    assert_eq!(genres.check(&json!("jazz")).await?, None);
    assert!(TagsRule::of("label").check(&json!("live")).await?.is_some());
    assert!(genres.check(&json!(["polka"])).await?.is_some());
    assert!(genres.check(&json!(["jazz", "jazz"])).await?.is_none());
    let labels = TagsRule::of("label").max(Some(2));
    assert_eq!(labels.check(&json!(["new", "fresh"])).await?, None);
    assert!(labels.check(&json!(["a", "b", "c"])).await?.is_some());
    assert!(TagsRule::of("label").by_id().check(&json!(["999999"])).await?.is_some());
    assert!(TagsRule::of("label").check(&json!([{"nested": true}])).await?.is_some());
    Ok(())
}

#[laravel::test(app = common::create)]
async fn popular_on_a_taggable_reports_each_tags_count(app: Application) -> laravel::Result<()> {
    let _ = &app;
    let tag = tags().await?.tag_type("tag")?;
    for body in ["x", "y"] {
        create!(Note { body: body })
            .await?
            .attach_tags(["d", "e"], None)
            .await?;
    }
    create!(Note { body: "z" }).await?.attach_tags("d", None).await?;
    let counted = tag.popular_with_counts(None, &PopularOn::of::<Note>()).await?;
    let pairs: Vec<(String, i64)> = counted
        .iter()
        .map(|popular| (popular.tag.slug_text().unwrap_or_default(), popular.taggables_count))
        .collect();
    assert_eq!(pairs, [("d".to_owned(), 3), ("e".to_owned(), 2)]);
    Ok(())
}

#[laravel::test(app = common::create)]
async fn the_php_tag_scopes_are_conditions(app: Application) -> laravel::Result<()> {
    let _ = &app;
    let tags = common::define_types().await?;
    let genre = tags.tag_type("genre")?;
    let music = genre.make("Music").create().await?;
    let jazz = genre.make("Jazz").under(Some(&music)).create().await?;
    genre.make("Bebop").under(Some(&jazz)).create().await?;
    let team = common::team("Acme").await?;
    tags.tag_type("label")?
        .within(Some(&common::team_ref(&team)), true)
        .make("Ours")
        .create()
        .await?;
    let slugs = |found: Vec<tags_for_rust_laravel::Tag>| common::slugs(&found);
    assert_eq!(
        slugs(
            tags_for_rust_laravel::Tag::query()
                .filter(tags_for_rust_laravel::Tag::of_type("genre"))
                .filter(tags_for_rust_laravel::Tag::roots())
                .get()
                .await?
        ),
        ["music"]
    );
    assert_eq!(
        slugs(
            tags_for_rust_laravel::Tag::query()
                .filter(tags_for_rust_laravel::Tag::descendants_of(&music, false))
                .order_by(tags_for_rust_laravel::Tag::id)
                .get()
                .await?
        ),
        ["jazz", "bebop"]
    );
    assert_eq!(
        tags_for_rust_laravel::Tag::query()
            .filter(tags_for_rust_laravel::Tag::descendants_of(&music, true))
            .count()
            .await?,
        3
    );
    assert_eq!(
        slugs(
            tags_for_rust_laravel::Tag::query()
                .filter(tags_for_rust_laravel::Tag::of_type("label"))
                .filter(tags_for_rust_laravel::Tag::global())
                .get()
                .await?
        ),
        [] as [&str; 0]
    );
    let team_ref = common::team_ref(&team);
    assert_eq!(
        tags_for_rust_laravel::Tag::query()
            .filter(tags_for_rust_laravel::Tag::within(Some(&team_ref), false)?)
            .count()
            .await?,
        1
    );
    assert_eq!(
        tags_for_rust_laravel::Tag::query()
            .filter(tags_for_rust_laravel::Tag::within(None, true)?)
            .count()
            .await?,
        3
    );
    assert_eq!(
        slugs(
            tags_for_rust_laravel::Tag::ordered(
                tags_for_rust_laravel::Tag::query().filter(tags_for_rust_laravel::Tag::of_type("genre"))
            )
            .get()
            .await?
        ),
        ["music", "jazz", "bebop"]
    );
    Ok(())
}

#[test]
fn the_factory_refuses_a_scope_key_that_is_not_an_integer() {
    use package_toolkit_for_rust_laravel::reference::{ModelRef, RefKey};
    let scope = ModelRef::new("team", RefKey::String("not-a-number".to_owned()));
    assert!(tags_for_rust_laravel::Tag::factory().within(Some(&scope)).is_err());
    assert!(tags_for_rust_laravel::Tag::factory().within(None).is_ok());
}
