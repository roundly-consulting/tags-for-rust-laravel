//! Host fixtures: `User` (admins manage tags), `Team` (a scope), `Article` (taggable, soft
//! deletes), `ScopedArticle` (its team scopes its tags), `RestrictedArticle` (labels only) and
//! `Note`, the host's gate, and the test application.

#![allow(dead_code, missing_docs, clippy::missing_panics_doc)]

use std::sync::Arc;

use laravel::auth::{Authenticatable, RememberToken};
use laravel::foundation::ApplicationBuilder;
use laravel::hash::PasswordHash;
use laravel::http::Request;
use laravel::model::{create, model};
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use package_toolkit_for_rust_laravel::async_trait;
use package_toolkit_for_rust_laravel::reference::ModelRef;
use query_builder_for_rust_laravel::QueryBuilderServiceProvider;
use sluggable_for_rust_laravel::SluggableServiceProvider;
use tags_for_rust_laravel::{SoftDeletable, TagType, Taggable, TagsGate, TagsServiceProvider};
use translatable_for_rust_laravel::TranslatableServiceProvider;

laravel::db::migrations!(pub fn fixture_migrations = "tests/migrations");

pub const DIR: &str = env!("CARGO_MANIFEST_DIR");

#[model(table = "users", morph = "User")]
#[derive(Authenticatable)]
pub struct User {
    pub id: i64,
    #[auth(username)]
    pub name: String,
    #[default]
    pub is_admin: bool,
    pub team_id: Option<i64>,
    #[serde(skip)]
    pub password: PasswordHash,
    #[serde(skip)]
    pub remember_token: Option<RememberToken>,
    pub created_at: Option<Timestamp>,
    pub updated_at: Option<Timestamp>,
}

#[model(table = "teams", morph = "Team")]
pub struct Team {
    pub id: i64,
    pub name: String,
    pub created_at: Option<Timestamp>,
    pub updated_at: Option<Timestamp>,
    pub deleted_at: Option<Timestamp>,
}

impl SoftDeletable for Team {
    const DELETED_AT: Option<&'static str> = Some("deleted_at");
}

#[model(table = "articles", morph = "Article")]
pub struct Article {
    pub id: i64,
    #[default]
    pub title: String,
    pub team_id: Option<i64>,
    #[default]
    pub listed: bool,
    pub created_at: Option<Timestamp>,
    pub updated_at: Option<Timestamp>,
    pub deleted_at: Option<Timestamp>,
}

impl Taggable for Article {}

impl SoftDeletable for Article {
    const DELETED_AT: Option<&'static str> = Some("deleted_at");
}

#[model(table = "articles", morph = "ScopedArticle")]
pub struct ScopedArticle {
    pub id: i64,
    #[default]
    pub title: String,
    pub team_id: Option<i64>,
    #[default]
    pub listed: bool,
    pub created_at: Option<Timestamp>,
    pub updated_at: Option<Timestamp>,
    pub deleted_at: Option<Timestamp>,
}

impl SoftDeletable for ScopedArticle {
    const DELETED_AT: Option<&'static str> = Some("deleted_at");
}

impl Taggable for ScopedArticle {
    fn tag_scope(&self) -> Option<ModelRef> {
        self.team_id.map(|team| ModelRef::new("Team", team))
    }
}

#[model(table = "articles", morph = "RestrictedArticle")]
pub struct RestrictedArticle {
    pub id: i64,
    #[default]
    pub title: String,
    pub team_id: Option<i64>,
    #[default]
    pub listed: bool,
    pub created_at: Option<Timestamp>,
    pub updated_at: Option<Timestamp>,
    pub deleted_at: Option<Timestamp>,
}

impl SoftDeletable for RestrictedArticle {
    const DELETED_AT: Option<&'static str> = Some("deleted_at");
}

impl Taggable for RestrictedArticle {
    fn tag_types(&self) -> Option<Vec<String>> {
        Some(vec!["label".to_owned()])
    }
}

#[model(table = "notes", morph = "Note")]
pub struct Note {
    pub id: i64,
    #[default]
    pub body: String,
    pub created_at: Option<Timestamp>,
    pub updated_at: Option<Timestamp>,
    pub removed_at: Option<Timestamp>,
}

impl Taggable for Note {}

// A soft-delete column of another name (PHP's `const DELETED_AT = 'removed_at'`).
impl SoftDeletable for Note {
    const DELETED_AT: Option<&'static str> = Some("removed_at");
}

/// The host's gates as an app defines them: admins manage; anyone may use a scope.
pub struct AdminsManage;

#[async_trait]
impl TagsGate for AdminsManage {
    async fn allows(&self, _ability: &str, request: &Request, _tag_type: &TagType, _scope: Option<&ModelRef>) -> bool {
        matches!(request.user::<User>().await, Ok(Some(user)) if user.is_admin)
    }

    async fn allows_scope(&self, _ability: &str, _request: &Request, _scope: &ModelRef) -> bool {
        true
    }
}

pub fn provider() -> TagsServiceProvider {
    TagsServiceProvider::new()
        .taggable::<Article>("article")
        .taggable::<ScopedArticle>("scoped_article")
        .taggable::<RestrictedArticle>("restricted_article")
        .taggable::<Note>("note")
        .scope::<Team>("team")
}

fn environment(envs: &[(&str, &str)]) -> Vec<(String, String)> {
    let mut all = vec![
        (
            "DB_CONNECTION".to_owned(),
            std::env::var("DB_CONNECTION").unwrap_or_else(|_| "sqlite".to_owned()),
        ),
        (
            "DATABASE_URL".to_owned(),
            std::env::var("DATABASE_URL").unwrap_or_else(|_| "sqlite::memory:".to_owned()),
        ),
        ("TRANSLATABLE_LOCALES".to_owned(), "en,sk".to_owned()),
        ("TRANSLATABLE_FALLBACK_LOCALE".to_owned(), "en".to_owned()),
        ("TAGS_ROUTES".to_owned(), "true".to_owned()),
    ];
    all.extend(envs.iter().map(|(key, value)| ((*key).to_owned(), (*value).to_owned())));
    all
}

pub fn configure_with(provider: TagsServiceProvider, envs: &[(&str, &str)]) -> ApplicationBuilder {
    testing_for_rust_laravel::app::configure(DIR, SluggableServiceProvider)
        .with_providers(|providers| {
            providers.add(TranslatableServiceProvider);
            providers.add(QueryBuilderServiceProvider);
            providers.add(provider);
        })
        .with_auth(|auth, _| {
            auth.session::<laravel::model::Users<User>>();
        })
        .with_envs(environment(envs))
        .with_migrations(fixture_migrations())
        .refresh_database()
}

pub fn configure() -> ApplicationBuilder {
    configure_with(provider(), &[])
}

pub fn create() -> Application {
    configure().create()
}

pub fn create_with(envs: &[(&str, &str)]) -> Application {
    configure_with(provider(), envs).create()
}

/// Binds the host's gate.
pub fn gates(app: &Application) {
    app.swap_as(Arc::new(AdminsManage) as Arc<dyn TagsGate>);
}

pub async fn user(admin: bool) -> laravel::Result<User> {
    create!(User {
        name: if admin { "Admin" } else { "Reader" }.to_owned(),
        is_admin: admin,
        password: "secret",
    })
    .await
}

pub async fn team(name: &str) -> laravel::Result<Team> {
    create!(Team { name: name.to_owned() }).await
}

pub async fn article(title: &str) -> laravel::Result<Article> {
    create!(Article {
        title: title.to_owned()
    })
    .await
}

pub async fn scoped_article(title: &str, team: Option<&Team>) -> laravel::Result<ScopedArticle> {
    create!(ScopedArticle {
        title: title.to_owned(),
        team_id: team.map(|team| team.id),
    })
    .await
}

pub fn team_ref(team: &Team) -> ModelRef {
    ModelRef::new("Team", team.id)
}

/// 2026-01-02 03:04:05 UTC, the contract scenario's clock.
pub fn contract_now() -> Timestamp {
    "2026-01-02T03:04:05Z".parse().unwrap_or_default()
}

/// The error code of a failed call.
pub fn code<T: std::fmt::Debug>(result: Result<T, tags_for_rust_laravel::TagsError>) -> &'static str {
    match result {
        Ok(value) => panic!("expected an error, got {value:?}"),
        Err(error) => error.error_code(),
    }
}

/// The scenario's types: a curated single-choice `genre` tree and free-form `label`s, up to five.
pub async fn define_types() -> laravel::Result<tags_for_rust_laravel::Tags> {
    let tags = tags_for_rust_laravel::tags().await?;
    tags.define("genre", |rules| {
        rules
            .hierarchical(None)
            .single()
            .label([("en", "Genre"), ("sk", "Žáner")])
    })?;
    tags.define("label", |rules| rules.max(Some(5)).free_form())?;
    Ok(tags)
}

/// The tags' English names, in order.
pub fn names(tags: &[tags_for_rust_laravel::Tag]) -> Vec<String> {
    tags.iter().filter_map(tags_for_rust_laravel::Tag::name_text).collect()
}

/// The tag as stored now, trashed or not.
pub async fn fresh(tag: &tags_for_rust_laravel::Tag) -> laravel::Result<tags_for_rust_laravel::Tag> {
    tags_for_rust_laravel::Tag::query()
        .filter(tags_for_rust_laravel::Tag::id.eq(tag.id))
        .first()
        .await?
        .ok_or_else(|| laravel::Error::msg("the tag is gone"))
}

/// The tags' English slugs, in order.
pub fn slugs(tags: &[tags_for_rust_laravel::Tag]) -> Vec<String> {
    tags.iter().filter_map(tags_for_rust_laravel::Tag::slug_text).collect()
}
