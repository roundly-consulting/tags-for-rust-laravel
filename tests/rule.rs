//! The validation rule, case for case the PHP twin's `tags_rule_*` tests. Messages keep
//! `:attribute` for the host's validator to fill.

// Its host fixtures are integer-keyed: the `uuid-keys` / `ulid-keys` builds run `string_keys.rs`.
#![cfg(not(any(feature = "uuid-keys", feature = "ulid-keys")))]

mod common;

use laravel::model::create;
use laravel::testing::prelude::*;
use serde_json::{Value, json};
use tags_for_rust_laravel::{TaggableRef, TagsRule, tags};

/// The PHP `beforeEach`: genre (hierarchical, single) Music > Jazz and Rock; label (max 3).
async fn world() -> laravel::Result<()> {
    let tags = tags().await?;
    tags.define("genre", |rules| rules.hierarchical(None).single())?;
    tags.define("label", |rules| rules.max(Some(3)))?;
    let genre = tags.tag_type("genre")?;
    let music = genre.make("Music").create().await?;
    genre.make("Jazz").under(Some(&music)).create().await?;
    genre.make("Rock").create().await?;
    Ok(())
}

async fn check(rule: &TagsRule, value: Value) -> laravel::Result<Option<String>> {
    Ok(rule.check(&value).await?)
}

#[laravel::test(app = common::create)]
async fn curated_and_free_form_entries(app: Application) -> laravel::Result<()> {
    let _ = &app;
    world().await?;
    let genre = TagsRule::of("genre");
    assert_eq!(check(&genre, json!("jazz")).await?, None);
    assert_eq!(
        check(&genre, json!("Polka")).await?.as_deref(),
        Some("The :attribute contains the unknown tag [Polka].")
    );
    let label = TagsRule::of("label");
    assert_eq!(check(&label, json!(["Brand new", "Other"])).await?, None);
    assert_eq!(
        check(&label, json!(["!!!"])).await?.as_deref(),
        Some("The :attribute contains an invalid tag [!!!].")
    );
    assert!(check(&label, json!([["nested"]])).await?.is_some());
    assert_eq!(tags_for_rust_laravel::Tag::query().count().await?, 3);
    Ok(())
}

// Integer tag keys only, as the PHP twin skips it for uuid/ulid keys.
#[cfg(not(any(feature = "ulid-ids", feature = "uuid-ids")))]
#[laravel::test(app = common::create)]
async fn entries_by_key(app: Application) -> laravel::Result<()> {
    let _ = &app;
    world().await?;
    let live = tags().await?.tag_type("label")?.make("Live").create().await?;
    let jazz = tags().await?.tag_type("genre")?.find_or_fail("jazz").await?;
    let by_id = TagsRule::of("label").by_id();
    assert_eq!(check(&by_id, json!([live.id.to_string()])).await?, None);
    assert!(check(&by_id, json!([jazz.id])).await?.is_some());
    assert!(
        check(&by_id, json!(["abc"]))
            .await?
            .unwrap_or_default()
            .contains("invalid")
    );
    assert!(
        check(&by_id, json!([999_999]))
            .await?
            .unwrap_or_default()
            .contains("unknown tag [999999]")
    );
    assert_eq!(check(&by_id, json!([])).await?, None);
    Ok(())
}

#[laravel::test(app = common::create)]
async fn scopes_limit_what_resolves(app: Application) -> laravel::Result<()> {
    let _ = &app;
    world().await?;
    let acme = common::team("Acme").await?;
    let globex = common::team("Globex").await?;
    let acme_ref = common::team_ref(&acme);
    let globex_ref = common::team_ref(&globex);
    tags()
        .await?
        .tag_type("genre")?
        .within(Some(&acme_ref), true)
        .make("Teamcore")
        .create()
        .await?;
    let theirs = tags()
        .await?
        .tag_type("label")?
        .within(Some(&globex_ref), true)
        .make("Theirs")
        .create()
        .await?;
    assert!(check(&TagsRule::of("genre"), json!("teamcore")).await?.is_some());
    assert_eq!(
        check(&TagsRule::of("genre").within(Some(acme_ref.clone())), json!("teamcore")).await?,
        None
    );
    assert_eq!(
        check(&TagsRule::of("genre").within(Some(acme_ref.clone())), json!("jazz")).await?,
        None
    );
    assert!(
        check(&TagsRule::of("genre").within(None), json!("teamcore"))
            .await?
            .is_some()
    );
    let by_id = TagsRule::of("label").by_id();
    assert!(
        check(&by_id.clone().within(Some(acme_ref)), json!([theirs.id]))
            .await?
            .is_some()
    );
    assert_eq!(
        check(&by_id.within(Some(globex_ref.clone())), json!([theirs.id])).await?,
        None
    );
    // A taggable's own scope, unless `within` names another.
    tags()
        .await?
        .tag_type("genre")?
        .within(Some(&globex_ref), true)
        .make("Globexcore")
        .create()
        .await?;
    let draft = common::scoped_article("a", Some(&acme)).await?;
    let rule = TagsRule::of("genre").taggable(TaggableRef::of(&draft)?);
    assert!(check(&rule, json!("globexcore")).await?.is_some());
    assert_eq!(check(&rule, json!("teamcore")).await?, None);
    assert_eq!(check(&rule.within(Some(globex_ref)), json!("globexcore")).await?, None);
    Ok(())
}

#[laravel::test(app = common::create)]
async fn a_taggable_limits_the_types(app: Application) -> laravel::Result<()> {
    let _ = &app;
    world().await?;
    let restricted = create!(common::RestrictedArticle { title: "r".to_owned() }).await?;
    let taggable = TaggableRef::of(&restricted)?;
    assert_eq!(
        check(&TagsRule::of("label").taggable(taggable.clone()), json!(["x"])).await?,
        None
    );
    assert_eq!(
        check(&TagsRule::of("genre").taggable(taggable), json!("jazz"))
            .await?
            .as_deref(),
        Some("The :attribute cannot be used on this record.")
    );
    Ok(())
}

#[laravel::test(app = common::create)]
async fn the_maximum_is_the_smaller_of_the_types_and_the_rules(app: Application) -> laravel::Result<()> {
    let _ = &app;
    world().await?;
    assert_eq!(
        check(&TagsRule::of("label"), json!(["a", "b", "c", "d"]))
            .await?
            .as_deref(),
        Some("The :attribute may hold at most 3 tags.")
    );
    assert_eq!(
        check(&TagsRule::of("label").max(Some(1)), json!(["a", "b"]))
            .await?
            .as_deref(),
        Some("The :attribute may hold only one tag.")
    );
    assert_eq!(
        check(&TagsRule::of("label").max(Some(10)), json!(["a", "b"])).await?,
        None
    );
    assert!(
        check(&TagsRule::of("tag").max(Some(3)), json!(["a", "b", "c", "d"]))
            .await?
            .is_some()
    );
    assert_eq!(
        common::code(TagsRule::of("nope").check(&json!([])).await),
        "unknown_tag_type"
    );
    Ok(())
}
