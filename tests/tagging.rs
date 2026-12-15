//! Tagging: inputs, types, limits, scopes, events and usage counts.

// Its host fixtures are integer-keyed: the `uuid-keys` / `ulid-keys` builds run `string_keys.rs`.
#![cfg(not(any(feature = "uuid-keys", feature = "ulid-keys")))]

mod common;

use common::{Article, Note, RestrictedArticle, ScopedArticle};
use laravel::db;
use laravel::event;
use laravel::model::create;
use laravel::testing::prelude::*;
use package_toolkit_for_rust_laravel::reference::ModelRef;
use tags_for_rust_laravel::data::TagInput;
use tags_for_rust_laravel::events::{Tagged, Untagged};
use tags_for_rust_laravel::{Tag, TagKey, Taggable, tags};

async fn setup() -> laravel::Result<(tags_for_rust_laravel::Tags, Article)> {
    let tags = tags().await?;
    tags.define("genre", |rules| rules.hierarchical(None).single())?;
    tags.define("label", |rules| rules.max(Some(3)))?;
    let article = common::article("Concert").await?;
    Ok((tags, article))
}

async fn slugs_of(model: &impl Taggable<Key = i64>, tag_type: Option<&str>) -> laravel::Result<Vec<String>> {
    let tags = match tag_type {
        Some(name) => model.tags_of(name).await?,
        None => model.all_tags().await?,
    };
    let mut slugs = common::slugs(&tags);
    slugs.sort();
    Ok(slugs)
}

async fn taggings() -> laravel::Result<u64> {
    db::table("taggables").count().await
}

#[laravel::test(app = common::create)]
async fn models_keys_slugs_and_names_are_accepted(app: Application) -> laravel::Result<()> {
    let _ = &app;
    let (tags, article) = setup().await?;
    let label = tags.tag_type("label")?;
    let live = label.make("Live").create().await?;
    let outdoor = label.make("Outdoor").create().await?;
    label.make("Late night").create().await?;
    article
        .attach_tags(
            Vec::<TagInput>::from([(&live).into(), TagKey::of(outdoor.id).into(), "late-night".into()]),
            Some("label"),
        )
        .await?;
    assert_eq!(
        slugs_of(&article, Some("label")).await?,
        ["late-night", "live", "outdoor"]
    );
    Ok(())
}

#[laravel::test(app = common::create)]
async fn duplicate_inputs_collapse(app: Application) -> laravel::Result<()> {
    let _ = &app;
    let (tags, article) = setup().await?;
    let live = tags.tag_type("label")?.make("Live").create().await?;
    let changes = tags
        .attach(
            &article,
            Vec::<TagInput>::from([
                (&live).into(),
                "live".into(),
                "LIVE".into(),
                "Fresh".into(),
                "fresh!".into(),
            ]),
            Some("label"),
        )
        .await?;
    assert_eq!(common::slugs(&changes.attached), ["live", "fresh"]);
    assert_eq!(common::slugs(&changes.created), ["fresh"]);
    assert_eq!(taggings().await?, 2);
    assert_eq!(Tag::query().count().await?, 2);
    Ok(())
}

#[laravel::test(app = common::create)]
async fn trashed_and_unknown_tags_are_refused(app: Application) -> laravel::Result<()> {
    let _ = &app;
    let (tags, article) = setup().await?;
    let label = tags.tag_type("label")?;
    let live = label.make("Live").create().await?;
    let live = label.delete(&live, tags_for_rust_laravel::TagChildren::Refuse).await?;
    let error = article.attach_tags(&live, Some("label")).await.unwrap_err();
    assert!(error.to_string().contains("deleted"), "{error}");
    assert_eq!(
        common::code(article.attach_tags(TagKey::of(live.id), Some("label")).await),
        "tag_not_found"
    );
    let error = article
        .attach_tags(TagKey::of(999_999), Some("label"))
        .await
        .unwrap_err();
    assert!(error.to_string().contains("999999"), "{error}");
    assert_eq!(taggings().await?, 0);
    Ok(())
}

#[laravel::test(app = common::create)]
async fn the_type_comes_from_models_and_keys(app: Application) -> laravel::Result<()> {
    let _ = &app;
    let (tags, article) = setup().await?;
    let jazz = tags.tag_type("genre")?.make("Jazz").create().await?;
    let live = tags.tag_type("label")?.make("Live").create().await?;
    let changes = tags
        .attach(
            &article,
            Vec::<TagInput>::from([(&jazz).into(), TagKey::of(live.id).into(), "free".into()]),
            None,
        )
        .await?;
    assert_eq!(slugs_of(&article, Some("genre")).await?, ["jazz"]);
    assert_eq!(slugs_of(&article, Some("label")).await?, ["live"]);
    assert_eq!(slugs_of(&article, Some("tag")).await?, ["free"]);
    assert_eq!(changes.of_type("genre").attached.len(), 1);
    Ok(())
}

#[laravel::test(app = common::create)]
async fn types_curation_and_limits_are_enforced(app: Application) -> laravel::Result<()> {
    let _ = &app;
    let (tags, article) = setup().await?;
    let genre = tags.tag_type("genre")?;
    let jazz = genre.make("Jazz").create().await?;
    genre.make("Rock").create().await?;
    assert_eq!(
        common::code(article.attach_tags(&jazz, Some("label")).await),
        "tag_type_mismatch"
    );
    assert_eq!(
        common::code(article.detach_tags(&jazz, Some("label")).await),
        "tag_type_mismatch"
    );
    let error = article.attach_tags("Polka", Some("genre")).await.unwrap_err();
    assert!(error.to_string().contains("Polka"), "{error}");

    article.attach_tags(["a", "b"], Some("label")).await?;
    let error = article.attach_tags(["c", "d"], Some("label")).await.unwrap_err();
    assert!(error.to_string().contains("at most 3 tags"), "{error}");
    assert_eq!(slugs_of(&article, Some("label")).await?, ["a", "b"]);
    assert_eq!(Tag::query().count().await?, 4);
    article.sync_tags("jazz", Some("genre")).await?;
    let error = article.attach_tags("rock", Some("genre")).await.unwrap_err();
    assert!(error.to_string().contains("only one tag"), "{error}");
    assert_eq!(
        common::code(article.attach_tags("x", Some("nope")).await),
        "unknown_tag_type"
    );
    Ok(())
}

#[laravel::test(app = common::create)]
async fn sync_replaces_within_one_type(app: Application) -> laravel::Result<()> {
    let _ = &app;
    let (tags, article) = setup().await?;
    article.attach_tags(["a", "b"], Some("label")).await?;
    article.attach_tags("loose", None).await?;
    let changes = tags.sync(&article, ["b", "c"], Some("label")).await?;
    assert_eq!(slugs_of(&article, Some("label")).await?, ["b", "c"]);
    assert_eq!(slugs_of(&article, Some("tag")).await?, ["loose"]);
    assert_eq!(common::slugs(&changes.attached), ["c"]);
    assert_eq!(common::slugs(&changes.detached), ["a"]);
    assert_eq!(
        common::code(article.sync_tags(["a", "b", "c", "d"], Some("label")).await),
        "tag_limit_exceeded"
    );
    article.sync_tags(Vec::<&str>::new(), Some("label")).await?;
    assert_eq!(slugs_of(&article, Some("label")).await?, [] as [std::string::String; 0]);

    let genre = tags.tag_type("genre")?;
    genre.make("Jazz").create().await?;
    genre.make("Rock").create().await?;
    article.sync_tags("jazz", Some("genre")).await?;
    article.sync_tags("rock", Some("genre")).await?;
    assert_eq!(
        article
            .tag_of("genre")
            .await?
            .and_then(|tag| tag.slug_text())
            .as_deref(),
        Some("rock")
    );
    Ok(())
}

#[laravel::test(app = common::create)]
async fn detach_and_clear(app: Application) -> laravel::Result<()> {
    let _ = &app;
    let (tags, article) = setup().await?;
    article.attach_tags(["a", "b"], Some("label")).await?;
    article.attach_tags("loose", None).await?;
    let changes = tags.detach(&article, ["a", "nope", ""], Some("label")).await?;
    assert_eq!(changes.detached.len(), 1);
    assert!(tags.detach(&article, "a", Some("label")).await?.is_empty());
    assert!(
        tags.detach(&article, TagKey::of(999_999), Some("label"))
            .await?
            .is_empty()
    );
    article.clear_tags(Some("label")).await?;
    assert_eq!(slugs_of(&article, None).await?, ["loose"]);
    article.clear_tags(None).await?;
    assert_eq!(slugs_of(&article, None).await?, [] as [std::string::String; 0]);
    assert!(!article.has_any_tags(["a", "loose"], None).await?);
    Ok(())
}

#[laravel::test(app = common::create)]
async fn the_checks_run_in_order_from_both_sides(app: Application) -> laravel::Result<()> {
    let _ = &app;
    let (tags, article) = setup().await?;
    let jazz = tags.tag_type("genre")?.make("Jazz").create().await?;
    let team = common::team("Acme").await?;
    let theirs = tags
        .tag_type("label")?
        .within(Some(&common::team_ref(&team)), true)
        .make("Theirs")
        .create()
        .await?;
    let restricted = create!(RestrictedArticle { title: "Labels only" }).await?;
    assert_eq!(
        common::code(restricted.attach_tags(&jazz, Some("label")).await),
        "tag_type_mismatch"
    );
    let error = restricted.attach_tags(&jazz, None).await.unwrap_err();
    assert_eq!(error.error_code(), "tag_type_not_allowed");
    assert!(error.to_string().contains("RestrictedArticle"), "{error}");
    assert_eq!(
        common::code(article.attach_tags(&theirs, Some("label")).await),
        "tag_not_found"
    );
    restricted.attach_tags("live", Some("label")).await?;
    assert_eq!(slugs_of(&restricted, Some("label")).await?, ["live"]);

    tags.define("only", |rules| rules.on(["article"]))?;
    let note = create!(Note { body: "x" }).await?;
    let error = note.attach_tags("x", Some("only")).await.unwrap_err();
    assert!(error.to_string().contains("Note"), "{error}");
    assert_eq!(tags.attach(&article, "x", Some("only")).await?.attached.len(), 1);
    Ok(())
}

#[laravel::test(app = common::create)]
async fn scoped_models_see_their_scope_and_global_tags(app: Application) -> laravel::Result<()> {
    let _ = &app;
    let (tags, _) = setup().await?;
    let acme = common::team("Acme").await?;
    let label = tags.tag_type("label")?;
    let global = label.make("Shared").create().await?;
    let local = label
        .within(Some(&common::team_ref(&acme)), true)
        .make("Local")
        .create()
        .await?;
    let scoped = common::scoped_article("Scoped", Some(&acme)).await?;
    scoped.attach_tags(["shared", "local", "fresh"], Some("label")).await?;
    let attached = scoped.tags_of("label").await?;
    assert_eq!(attached.len(), 3);
    assert!(attached.iter().any(|tag| tag.id == global.id));
    assert!(attached.iter().any(|tag| tag.id == local.id));
    let fresh = attached
        .iter()
        .find(|tag| tag.slug_text().as_deref() == Some("fresh"))
        .cloned();
    assert_eq!(fresh.and_then(|tag| tag.scope()), Some(common::team_ref(&acme)));
    let unscoped: ScopedArticle = common::scoped_article("No team", None).await?;
    assert_eq!(
        common::code(unscoped.attach_tags(&local, Some("label")).await),
        "tag_not_found"
    );
    Ok(())
}

#[laravel::test(app = common::create)]
async fn writes_fire_events_only_when_something_changes(app: Application) -> laravel::Result<()> {
    let _ = &app;
    let (tags, article) = setup().await?;
    article.attach_tags("live", Some("label")).await?;
    let events = event::fake().only::<Tagged>().only::<Untagged>();
    assert!(tags.attach(&article, "live", Some("label")).await?.is_empty());
    assert!(tags.sync(&article, ["live"], Some("label")).await?.is_empty());
    assert!(tags.detach(&article, "absent", Some("label")).await?.is_empty());
    assert!(
        tags.attach(&article, Vec::<&str>::new(), Some("label"))
            .await?
            .is_empty()
    );
    events.assert_not_dispatched::<Tagged>();
    events.assert_not_dispatched::<Untagged>();
    article.attach_tags("new", Some("label")).await?;
    events.assert_dispatched::<Tagged>();
    article.detach_tags("new", Some("label")).await?;
    events.assert_dispatched::<Untagged>();
    Ok(())
}

#[laravel::test(app = common::create)]
async fn usage_counts_follow_every_write_and_hard_deletes(app: Application) -> laravel::Result<()> {
    let _ = &app;
    let (_, article) = setup().await?;
    let second = common::article("Second").await?;
    article.attach_tags(["a", "b"], Some("label")).await?;
    second.attach_tags("a", Some("label")).await?;
    let a = |tags: Vec<Tag>| tags.into_iter().find(|tag| tag.slug_text().as_deref() == Some("a"));
    assert_eq!(a(article.tags_of("label").await?).map(|tag| tag.usage_count), Some(2));
    second.delete().await?;
    assert_eq!(a(article.tags_of("label").await?).map(|tag| tag.usage_count), Some(1));
    assert_eq!(taggings().await?, 2);
    assert!(article.has_all_tags(["a", "b"], Some("label")).await?);
    assert!(article.has_tag("a", Some("label")).await?);
    assert!(!article.has_tag("c", Some("label")).await?);
    let handle = article.tags().await?;
    assert_eq!(handle.model().reference, ModelRef::of(&article));
    Ok(())
}

fn without_notes() -> laravel::Application {
    common::configure_with(
        tags_for_rust_laravel::TagsServiceProvider::new()
            .taggable::<Article>("article")
            .scope::<common::Team>("team"),
        &[],
    )
    .create()
}

#[laravel::test(app = without_notes)]
async fn an_unregistered_model_cannot_be_tagged(app: Application) -> laravel::Result<()> {
    let _ = &app;
    let note = create!(Note { body: "Unregistered" }).await?;
    let error = tags().await?.for_model(&note).unwrap_err();
    assert!(
        matches!(error, tags_for_rust_laravel::TagsError::UnregisteredModel(_)),
        "{error}"
    );
    let error = note.attach_tags(["x"], None).await.unwrap_err();
    assert!(
        matches!(error, tags_for_rust_laravel::TagsError::UnregisteredModel(_)),
        "{error}"
    );
    assert_eq!(db::table("taggables").count().await?, 0);
    Ok(())
}

#[laravel::test(app = without_notes)]
async fn the_manager_refuses_an_unregistered_model(app: Application) -> laravel::Result<()> {
    let _ = &app;
    let note = create!(Note { body: "Unregistered" }).await?;
    let tags = tags().await?;
    let unregistered = |result: Result<_, tags_for_rust_laravel::TagsError>| {
        matches!(result, Err(tags_for_rust_laravel::TagsError::UnregisteredModel(_)))
    };
    assert!(unregistered(tags.attach(&note, ["Live"], Some("label")).await));
    assert!(unregistered(tags.sync(&note, ["Live"], Some("label")).await));
    assert!(unregistered(tags.detach(&note, ["Live"], Some("label")).await));
    assert!(unregistered(tags.clear(&note, None).await));
    let taggable = tags_for_rust_laravel::TaggableRef::of(&note)?;
    assert!(unregistered(
        tags.for_taggable(taggable.clone())
            .attach(["Live"], Some("label"))
            .await
    ));
    assert!(unregistered(
        tags.for_taggable(taggable).sync(["Live"], Some("label")).await
    ));
    assert_eq!(db::table("taggables").count().await?, 0);
    Ok(())
}

async fn failing_listener(
    _event: laravel::event::Event<tags_for_rust_laravel::events::TagCreated>,
) -> laravel::Result<()> {
    Err(laravel::Error::msg("host listener failed"))
}

fn failing_host_listener() -> laravel::Application {
    common::configure()
        .with_events(|events, _| {
            events.listen(failing_listener);
        })
        .create()
}

#[laravel::test(app = failing_host_listener)]
async fn a_listener_failing_after_the_commit_never_fails_a_stored_write(app: Application) -> laravel::Result<()> {
    let _ = &app;
    let tags = tags().await?;
    let created = tags.tag_type("tag")?.make("Stored").create().await?;
    assert_eq!(created.slug_text().as_deref(), Some("stored"));
    assert_eq!(Tag::query().count().await?, 1);
    Ok(())
}
