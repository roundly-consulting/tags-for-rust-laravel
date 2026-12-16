//! Tagged records and scope owners keyed by UUID or ULID (`TAGS_KEY_TYPE=uuid|ulid`), built with
//! the `uuid-keys` / `ulid-keys` feature: `cargo test --features sqlite,uuid-keys --test
//! string_keys`. The PHP twin's string-keyed `tags.key_type`; the integer-keyed suite is off in
//! these builds.

#![cfg(any(feature = "uuid-keys", feature = "ulid-keys"))]
#![allow(missing_docs)]

use std::sync::Arc;

use laravel::auth::{Authenticatable, RememberToken};
use laravel::db;
use laravel::hash::PasswordHash;
use laravel::http::Request;
use laravel::model::{create, model};
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use package_toolkit_for_rust_laravel::async_trait;
use query_builder_for_rust_laravel::QueryBuilderServiceProvider;
use serde_json::Value;
use sluggable_for_rust_laravel::SluggableServiceProvider;
use tags_for_rust_laravel::{
    HostColumns, HostKey, ModelRef, RefKey, SoftDeletable, Tag, TagChildren, TagFilter, TagType, Taggable, TaggableRef,
    Tagging, TagsError, TagsGate, TagsServiceProvider, host_key_type, parse_host_key, scopes, tags,
};
use translatable_for_rust_laravel::TranslatableServiceProvider;

laravel::db::migrations!(fn string_migrations = "tests/string_migrations");

/// The API's actor (integer-keyed: it is never tagged).
#[model(table = "users", morph = "User")]
#[derive(Authenticatable)]
pub struct User {
    pub id: i64,
    #[auth(username)]
    pub name: String,
    #[default]
    pub is_admin: bool,
    #[serde(skip)]
    pub password: PasswordHash,
    #[serde(skip)]
    pub remember_token: Option<RememberToken>,
    pub created_at: Option<Timestamp>,
    pub updated_at: Option<Timestamp>,
}

/// A scope owner keyed by UUID or ULID.
#[model(table = "teams", morph = "Team")]
pub struct Team {
    pub id: HostKey,
    pub name: String,
    pub created_at: Option<Timestamp>,
    pub updated_at: Option<Timestamp>,
    pub deleted_at: Option<Timestamp>,
}

impl SoftDeletable for Team {
    const DELETED_AT: Option<&'static str> = Some("deleted_at");
}

/// A taggable keyed by UUID or ULID, its tags scoped by its team.
#[model(table = "articles", morph = "Article")]
pub struct Article {
    pub id: HostKey,
    #[default]
    pub title: String,
    pub team_id: Option<HostKey>,
    pub created_at: Option<Timestamp>,
    pub updated_at: Option<Timestamp>,
    pub deleted_at: Option<Timestamp>,
}

impl SoftDeletable for Article {
    const DELETED_AT: Option<&'static str> = Some("deleted_at");
}

impl Taggable for Article {
    fn tag_scope(&self) -> Option<ModelRef> {
        self.team_id.map(|team| ModelRef::new("Team", team))
    }
}

/// Anyone may read and use a scope.
struct Open;

#[async_trait]
impl TagsGate for Open {
    async fn allows(&self, _ability: &str, _request: &Request, _tag_type: &TagType, _scope: Option<&ModelRef>) -> bool {
        true
    }

    async fn allows_scope(&self, _ability: &str, _request: &Request, _scope: &ModelRef) -> bool {
        true
    }
}

fn new_key() -> HostKey {
    #[cfg(feature = "uuid-keys")]
    {
        laravel::str::uuid7()
    }
    #[cfg(feature = "ulid-keys")]
    {
        laravel::str::ulid().into()
    }
}

fn configure(key_type: &str) -> laravel::foundation::ApplicationBuilder {
    let connection = std::env::var("DB_CONNECTION").unwrap_or_else(|_| "sqlite".to_owned());
    let url = std::env::var("DATABASE_URL").unwrap_or_else(|_| "sqlite::memory:".to_owned());
    testing_for_rust_laravel::app::configure(env!("CARGO_MANIFEST_DIR"), SluggableServiceProvider)
        .with_providers(|providers| {
            providers.add(TranslatableServiceProvider);
            providers.add(QueryBuilderServiceProvider);
            providers.add(
                TagsServiceProvider::new()
                    .taggable::<Article>("article")
                    .scope::<Team>("team"),
            );
        })
        .with_auth(|auth, _| {
            auth.session::<laravel::model::Users<User>>();
        })
        .with_envs([
            ("DB_CONNECTION".to_owned(), connection),
            ("DATABASE_URL".to_owned(), url),
            ("TRANSLATABLE_LOCALES".to_owned(), "en,sk".to_owned()),
            ("TRANSLATABLE_FALLBACK_LOCALE".to_owned(), "en".to_owned()),
            ("TAGS_ROUTES".to_owned(), "true".to_owned()),
            ("TAGS_KEY_TYPE".to_owned(), key_type.to_owned()),
        ])
        .with_migrations(string_migrations())
        .refresh_database()
}

fn keyed() -> Application {
    configure(host_key_type()).create()
}

async fn team(name: &str) -> laravel::Result<Team> {
    create!(Team {
        id: new_key(),
        name: name.to_owned()
    })
    .await
}

async fn article(title: &str, team: Option<&Team>) -> laravel::Result<Article> {
    create!(Article {
        id: new_key(),
        title: title.to_owned(),
        team_id: team.map(|team| team.id),
    })
    .await
}

fn team_ref(team: &Team) -> ModelRef {
    ModelRef::new("Team", team.id)
}

/// `key` as PHP writes it into a scope key: UUIDs and `HasUlids` ULIDs in lower case.
fn php_text(key: HostKey) -> String {
    key.to_string().to_lowercase()
}

/// `key` in the other case: a lower-case ULID (PHP's spelling) or an upper-case UUID.
fn other_case(key: HostKey) -> String {
    if host_key_type() == "ulid" {
        key.to_string().to_lowercase()
    } else {
        key.to_string().to_uppercase()
    }
}

fn slugs(tags: &[Tag]) -> Vec<String> {
    let mut slugs: Vec<String> = tags.iter().filter_map(Tag::slug_text).collect();
    slugs.sort();
    slugs
}

#[laravel::test(app = keyed)]
async fn string_keyed_records_are_tagged_queried_and_untagged(app: Application) -> laravel::Result<()> {
    let _ = &app;
    let tags = tags().await?;
    tags.define("label", |rules| rules)?;
    let one = article("One", None).await?;
    let two = article("Two", None).await?;
    one.attach_tags(["live", "outdoor"], Some("label")).await?;
    two.sync_tags(["live"], Some("label")).await?;
    assert_eq!(slugs(&one.tags_of("label").await?), ["live", "outdoor"]);

    let rows: Vec<Tagging> = db::table("taggables").order_by("taggable_id").get().await?;
    assert_eq!(rows.len(), 3);
    assert!(
        rows.iter()
            .all(|row| row.taggable_id == one.id || row.taggable_id == two.id)
    );
    let first = rows.iter().find(|row| row.taggable_id == one.id).cloned();
    assert_eq!(first.map(|row| row.taggable()), Some(ModelRef::new("Article", one.id)));
    let reference = TaggableRef::of(&one)?;
    assert_eq!((reference.id, reference.morph()), (one.id, "Article"));
    assert!(reference.is(&ModelRef::new("Article", one.id)));

    let host = HostColumns::of::<Article>();
    let ids = |found: Vec<Article>| {
        let mut ids: Vec<HostKey> = found.iter().map(|article| article.id).collect();
        ids.sort();
        ids
    };
    let mut both = vec![one.id, two.id];
    both.sort();
    let live = TagFilter::new(["live"]).of_type("label");
    let outdoor = TagFilter::new(["outdoor"]).of_type("label");
    assert_eq!(
        ids(Article::query().filter(scopes::any(&host, &live).await?).get().await?),
        both
    );
    assert_eq!(
        ids(Article::query()
            .filter(scopes::none(&host, &outdoor).await?)
            .get()
            .await?),
        [two.id]
    );

    one.detach_tags("outdoor", Some("label")).await?;
    assert_eq!(slugs(&one.all_tags().await?), ["live"]);
    Ok(())
}

#[laravel::test(app = keyed)]
async fn scoped_tags_key_their_owner_as_php_does(app: Application) -> laravel::Result<()> {
    let _ = &app;
    let tags = tags().await?;
    tags.define("label", |rules| rules)?;
    let acme = team("Acme").await?;
    let label = tags.tag_type("label")?;
    let local = label
        .within(Some(&team_ref(&acme)), true)
        .make("Local")
        .create()
        .await?;
    assert_eq!(local.scope_id, Some(acme.id));
    assert_eq!(local.scope(), Some(team_ref(&acme)));
    assert_eq!(local.scope_key, format!("Team#{}", php_text(acme.id)));

    // The team's article sees its scope's tag; a model of no team doesn't.
    let ours = article("Ours", Some(&acme)).await?;
    ours.attach_tags(["local", "fresh"], Some("label")).await?;
    let fresh = ours
        .tags_of("label")
        .await?
        .into_iter()
        .find(|tag| tag.slug_text().as_deref() == Some("fresh"));
    assert_eq!(fresh.and_then(|tag| tag.scope()), Some(team_ref(&acme)));
    let loose = article("Loose", None).await?;
    assert_eq!(
        loose
            .attach_tags(&local, Some("label"))
            .await
            .map_err(|error| error.error_code()),
        Err("tag_not_found")
    );

    // A ULID in lower case names the same owner; an upper-case UUID names none and is refused.
    let respelled = ModelRef::new("Team", other_case(acme.id));
    if host_key_type() == "ulid" {
        assert_eq!(parse_host_key(&respelled.id), Some(acme.id));
        let ids = async |scope: &ModelRef| -> laravel::Result<Vec<_>> {
            let mut ids: Vec<_> = label
                .within(Some(scope), false)
                .all()
                .await?
                .iter()
                .map(|tag| tag.id)
                .collect();
            ids.sort_unstable();
            Ok(ids)
        };
        let canonical = ids(&team_ref(&acme)).await?;
        assert_eq!((canonical.len(), canonical.contains(&local.id)), (2, true));
        assert_eq!(ids(&respelled).await?, canonical);
    } else {
        assert!(matches!(
            label.within(Some(&respelled), false).make("Other").create().await,
            Err(TagsError::KeyTypeMismatch(_))
        ));
    }
    Ok(())
}

/// Q28: host ULIDs are bound and stored lower case, as PHP's `HasUlids` writes them.
#[cfg(feature = "ulid-keys")]
#[laravel::test(app = keyed)]
async fn ulid_host_keys_are_stored_lower_case(app: Application) -> laravel::Result<()> {
    let _ = &app;
    let tags = tags().await?;
    tags.define("label", |rules| rules)?;
    let acme = team("Acme").await?;
    tags.tag_type("label")?
        .within(Some(&team_ref(&acme)), true)
        .make("Local")
        .create()
        .await?;
    article("One", Some(&acme))
        .await?
        .attach_tags(["live"], Some("label"))
        .await?;
    let lower = |keys: &[String]| keys.iter().all(|key| *key == key.to_lowercase());
    for (table, column) in [("taggables", "taggable_id"), ("tags", "scope_id"), ("articles", "id")] {
        let keys: Vec<String> = db::table(table)
            .filter(db::col(column).is_not_null())
            .select([column])
            .pluck(column)
            .await?;
        assert!(!keys.is_empty() && lower(&keys), "{table}.{column}: {keys:?}");
    }
    Ok(())
}

#[laravel::test(app = keyed)]
async fn a_key_the_build_does_not_store_is_refused(app: Application) -> laravel::Result<()> {
    let _ = &app;
    let tags = tags().await?;
    tags.define("label", |rules| rules)?;
    let label = tags.tag_type("label")?;
    for stranger in [
        ModelRef::new("Team", 5_i64),
        ModelRef::new("Team", "5"),
        ModelRef::new("Team", "not-a-key"),
    ] {
        assert!(
            matches!(
                label.within(Some(&stranger), true).make("Nope").create().await,
                Err(TagsError::KeyTypeMismatch(_))
            ),
            "{stranger:?}"
        );
        assert_eq!(parse_host_key(&stranger.id), None);
    }
    assert_eq!(parse_host_key(&RefKey::Int(5)), None);
    assert_eq!(Tag::query().count().await?, 0);
    Ok(())
}

#[laravel::test(app = keyed)]
async fn merges_move_string_keyed_taggings(app: Application) -> laravel::Result<()> {
    let _ = &app;
    let plain = tags().await?.tag_type("tag")?;
    let from = plain.make("Rock").create().await?;
    let into = plain.make("Rock music").create().await?;
    let one = article("One", None).await?;
    let both = article("Both", None).await?;
    one.attach_tags(&from, None).await?;
    both.attach_tags(vec![from.clone(), into.clone()], None).await?;
    let merge = plain.merge(&from, &into, TagChildren::Refuse).await?;
    assert_eq!((merge.moved, merge.deduplicated, merge.into.usage_count), (1, 1, 2));
    for model in [&one, &both] {
        let ids: Vec<_> = model.tags_of("tag").await?.iter().map(|tag| tag.id).collect();
        assert_eq!(ids, [into.id]);
    }
    Ok(())
}

#[laravel::test(app = keyed)]
async fn the_api_scope_parameter_takes_the_builds_keys(app: Application) -> laravel::Result<()> {
    app.swap_as(Arc::new(Open) as Arc<dyn TagsGate>);
    let tags = tags().await?;
    tags.define("label", |rules| rules)?;
    let acme = team("Acme").await?;
    let label = tags.tag_type("label")?;
    label.make("Printer").create().await?;
    label.within(Some(&team_ref(&acme)), true).make("Ours").create().await?;
    let user = create!(User {
        name: "Reader",
        password: "secret"
    })
    .await?;
    let get = async |uri: String| {
        let response = app
            .get(&uri)
            .header("accept", "application/json")
            .acting_as(&user)
            .await;
        let status = response.status().as_u16();
        (
            status,
            serde_json::from_str::<Value>(&response.text()).unwrap_or(Value::Null),
        )
    };
    let (status, body) = get(format!("/api/tags/label?scope=team:{}", acme.id)).await;
    assert_eq!((status, body["data"].as_array().map(Vec::len)), (200, Some(2)));
    let ours = body["data"]
        .as_array()
        .and_then(|tags| tags.iter().find(|tag| tag["slug"] == "ours").cloned())
        .unwrap_or(Value::Null);
    assert_eq!(ours["scope"]["id"], Value::String(acme.id.to_string()));
    for reference in [
        "team:5".to_owned(),
        format!("team:{}", new_key()),
        "team:abc".to_owned(),
    ] {
        let (status, _) = get(format!("/api/tags/label?scope={reference}")).await;
        assert_eq!(status, 422, "{reference}");
    }
    Ok(())
}

#[laravel::test(app = keyed)]
async fn the_doctor_reads_string_keyed_models(app: Application) -> laravel::Result<()> {
    let tags = tags().await?;
    tags.define("label", |rules| rules)?;
    let acme = team("Acme").await?;
    let globex = team("Globex").await?;
    let moved = article("Moved", Some(&acme)).await?;
    moved.attach_tags("local", Some("label")).await?;
    let findings = async || {
        let result = app.command("tags:doctor --json").await;
        serde_json::from_str::<Vec<Value>>(result.output().trim()).unwrap_or_default()
    };
    let sections = |found: &[Value]| -> Vec<String> {
        found
            .iter()
            .filter_map(|finding| finding["section"].as_str().map(str::to_owned))
            .collect()
    };
    // Both models fit `tags.key_type`, and the tagging sits inside its scope.
    assert!(!sections(&findings().await).contains(&"keys".to_owned()));
    assert!(!sections(&findings().await).contains(&"scopes".to_owned()));
    db::table("articles")
        .filter(db::col("id").eq(moved.id))
        .update(laravel::db::values! { team_id: globex.id })
        .await?;
    assert!(sections(&findings().await).contains(&"scopes".to_owned()));
    Ok(())
}

#[test]
fn a_key_type_other_than_the_build_stores_stops_the_boot() {
    for (value, boots) in [
        ("bigint", false),
        (if host_key_type() == "uuid" { "ulid" } else { "uuid" }, false),
        (host_key_type(), true),
        (&*format!(" {} ", host_key_type().to_uppercase()), true),
    ] {
        let booted = std::panic::catch_unwind(|| {
            let app = configure(value).create();
            let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build();
            runtime.map(|runtime| runtime.block_on(app.boot()))
        });
        let error = match booted {
            Ok(Ok(Ok(()))) => None,
            Ok(Ok(Err(error))) => Some(format!("{error:#}")),
            Ok(Err(error)) => Some(error.to_string()),
            Err(panic) => panic
                .downcast_ref::<String>()
                .cloned()
                .or_else(|| panic.downcast_ref::<&str>().map(|text| (*text).to_owned())),
        };
        if boots {
            assert_eq!(error, None, "{value:?}");
        } else {
            let error = error.unwrap_or_default();
            assert!(error.contains("tags.key_type"), "{value:?}: {error}");
        }
    }
}
