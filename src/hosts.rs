//! Host models: the records that carry tags ([`Taggable`]) and the owners tags are scoped to.
//!
//! The PHP twin names them by class (`tags.taggables`, `tags.scopes`, `on(Article::class)`).
//! Laravel Rust has no class lookup by name, so a host registers each model with the provider,
//! `TagsServiceProvider::new().taggable::<Article>("article").scope::<Team>("team")`, which
//! records its morph name, table and key column (and, for a taggable, how to load it) under an
//! alias the JSON API accepts.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use laravel::db::{self, col};
use laravel::model::Model;
use package_toolkit_for_rust_laravel::database::SoftDeletable;
use package_toolkit_for_rust_laravel::reference::{ModelRef, RefKey};

use crate::data::{TagChanges, TagSelection};
use crate::error::TagsError;
use crate::handle::TaggableTags;
use crate::models::Tag;
use crate::support::scope_key;

/// A record that carries tags (the PHP `Taggable` contract with the `HasTags` trait).
///
/// Implement it on a host model and register the model with
/// `TagsServiceProvider::new().taggable::<Article>("article")`. The two hooks say which scope the
/// record's new tags belong to and which types it accepts; every other method delegates to the
/// [`TagsApi`](crate::TagsApi), so the fake sees each call.
///
/// The [`SoftDeletable`] supertrait (re-exported) says whether the model is soft-deleted:
/// `impl SoftDeletable for Article { const DELETED_AT: Option<&'static str> = Some("deleted_at"); }`,
/// or `impl SoftDeletable for Article {}` for a model that never is. Its trashed rows are hidden
/// wherever PHP's `SoftDeletes` scope hides them.
pub trait Taggable: Model + SoftDeletable + Clone + Send + Sync + 'static
where
    Self::Key: Into<RefKey>,
{
    /// The owner the record's tags are scoped to (a team, a workspace), or `None` for global
    /// tags only (the PHP `tagScope()`).
    fn tag_scope(&self) -> Option<ModelRef> {
        None
    }

    /// The types the record accepts, or `None` for every type (the PHP `tagTypes()`).
    fn tag_types(&self) -> Option<Vec<String>> {
        None
    }

    /// The record's tags handle (`tags().await?.for_model(self)`).
    fn tags(&self) -> impl Future<Output = Result<TaggableTags, TagsError>> + Send {
        let taggable = TaggableRef::of(self);
        async move { crate::tags().await?.for_registered(taggable?) }
    }

    /// The record's live tags, ordered by position then key.
    fn all_tags(&self) -> impl Future<Output = Result<Vec<Tag>, TagsError>> + Send {
        let tags = self.tags();
        async move { tags.await?.all().await }
    }

    /// The record's tags of one type (the PHP `tagsOf`).
    fn tags_of(&self, tag_type: &str) -> impl Future<Output = Result<Vec<Tag>, TagsError>> + Send {
        let tags = self.tags();
        let tag_type = tag_type.to_owned();
        async move { tags.await?.of(&tag_type).await }
    }

    /// The record's first tag of one type (the PHP `tagOf`).
    fn tag_of(&self, tag_type: &str) -> impl Future<Output = Result<Option<Tag>, TagsError>> + Send {
        let tags = self.tags();
        let tag_type = tag_type.to_owned();
        async move { tags.await?.one(&tag_type).await }
    }

    /// Whether the record carries the tag (the PHP `hasTag`).
    fn has_tag(
        &self,
        tag: impl Into<crate::data::TagInput> + Send,
        tag_type: Option<&str>,
    ) -> impl Future<Output = Result<bool, TagsError>> + Send {
        let tags = self.tags();
        let tag = tag.into();
        let tag_type = tag_type.map(str::to_owned);
        async move { tags.await?.has(tag, tag_type.as_deref()).await }
    }

    /// Whether the record carries any of the tags (the PHP `hasAnyTags`).
    fn has_any_tags(
        &self,
        tags: impl Into<TagSelection> + Send,
        tag_type: Option<&str>,
    ) -> impl Future<Output = Result<bool, TagsError>> + Send {
        let handle = self.tags();
        let tags = tags.into();
        let tag_type = tag_type.map(str::to_owned);
        async move { handle.await?.has_any(tags, tag_type.as_deref()).await }
    }

    /// Whether the record carries every one of the tags (the PHP `hasAllTags`).
    fn has_all_tags(
        &self,
        tags: impl Into<TagSelection> + Send,
        tag_type: Option<&str>,
    ) -> impl Future<Output = Result<bool, TagsError>> + Send {
        let handle = self.tags();
        let tags = tags.into();
        let tag_type = tag_type.map(str::to_owned);
        async move { handle.await?.has_all(tags, tag_type.as_deref()).await }
    }

    /// Attaches tags: models, keys or names (the PHP `attachTags`).
    fn attach_tags(
        &self,
        tags: impl Into<TagSelection> + Send,
        tag_type: Option<&str>,
    ) -> impl Future<Output = Result<TagChanges, TagsError>> + Send {
        let handle = self.tags();
        let tags = tags.into();
        let tag_type = tag_type.map(str::to_owned);
        async move { handle.await?.attach(tags, tag_type.as_deref()).await }
    }

    /// Detaches tags (the PHP `detachTags`).
    fn detach_tags(
        &self,
        tags: impl Into<TagSelection> + Send,
        tag_type: Option<&str>,
    ) -> impl Future<Output = Result<TagChanges, TagsError>> + Send {
        let handle = self.tags();
        let tags = tags.into();
        let tag_type = tag_type.map(str::to_owned);
        async move { handle.await?.detach(tags, tag_type.as_deref()).await }
    }

    /// Replaces the record's tags of one type (the PHP `syncTags`).
    fn sync_tags(
        &self,
        tags: impl Into<TagSelection> + Send,
        tag_type: Option<&str>,
    ) -> impl Future<Output = Result<TagChanges, TagsError>> + Send {
        let handle = self.tags();
        let tags = tags.into();
        let tag_type = tag_type.map(str::to_owned);
        async move { handle.await?.sync(tags, tag_type.as_deref()).await }
    }

    /// Removes the record's tags, of one type or all (the PHP `clearTags`).
    fn clear_tags(&self, tag_type: Option<&str>) -> impl Future<Output = Result<TagChanges, TagsError>> + Send {
        let handle = self.tags();
        let tag_type = tag_type.map(str::to_owned);
        async move { handle.await?.clear(tag_type.as_deref()).await }
    }
}

/// A tagged record as the actions see it: its reference, table, scope and accepted types,
/// read from the model once.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaggableRef {
    /// The morph name and key.
    pub reference: ModelRef,
    /// The key ([`HostKey`](crate::keys::HostKey), `TAGS_KEY_TYPE`).
    pub id: crate::keys::HostKey,
    /// The model's table.
    pub table: String,
    /// The model's key column.
    pub key_column: String,
    /// The model's type name, for messages.
    pub model: String,
    /// The owner its tags are scoped to.
    pub scope: Option<ModelRef>,
    /// The types it accepts (`None`: every type).
    pub types: Option<Vec<String>>,
}

impl TaggableRef {
    /// The record `model`.
    ///
    /// # Errors
    ///
    /// [`TagsError::KeyTypeMismatch`] when the key isn't one `TAGS_KEY_TYPE` stores.
    pub fn of<M>(model: &M) -> Result<Self, TagsError>
    where
        M: Taggable,
        M::Key: Into<RefKey>,
    {
        let reference = ModelRef::of(model);
        let basename = M::META.name.to_owned();
        let id = scope_key::host_key(&reference.id).ok_or_else(|| TagsError::key_type_mismatch(&basename))?;
        Ok(Self {
            reference: ModelRef::new(reference.kind, id),
            id,
            table: M::META.table.to_owned(),
            key_column: M::META.key.name().to_owned(),
            model: basename,
            scope: model.tag_scope(),
            types: model.tag_types(),
        })
    }

    /// The morph name.
    pub fn morph(&self) -> &str {
        &self.reference.kind
    }

    /// Whether this record is `other` (same morph and key).
    pub fn is(&self, other: &ModelRef) -> bool {
        self.reference.kind == other.kind && scope_key::host_key(&other.id) == Some(self.id)
    }
}

type BoxFuture<T> = Pin<Box<dyn Future<Output = T> + Send>>;

/// Loads registered taggables by key.
pub(crate) type Loader =
    Arc<dyn Fn(Vec<crate::keys::HostKey>) -> BoxFuture<laravel::Result<Vec<TaggableRef>>> + Send + Sync>;

/// A registered host model.
#[derive(Clone)]
pub(crate) struct HostModel {
    /// The alias the JSON API accepts.
    pub alias: String,
    /// The morph name.
    pub morph: String,
    /// The table.
    pub table: String,
    /// The key column.
    pub key: String,
    /// The type name, for messages.
    pub basename: String,
    /// Loads taggables by key (taggables only).
    pub loader: Option<Loader>,
    /// The key's kind, as `tags.key_type` names it: `bigint`, `uuid`, `ulid`, else `string`.
    pub key_kind: &'static str,
    /// The model's connection (`None`: the default).
    pub connection: Option<&'static str>,
    /// The model's soft-delete column ([`SoftDeletable::DELETED_AT`]): its trashed rows are
    /// hidden, as PHP's `SoftDeletes` global scope hides them.
    pub deleted_at: Option<&'static str>,
}

/// The key type's kind, as `tags.key_type` names it.
fn key_kind<K>() -> &'static str {
    let name = std::any::type_name::<K>();
    match name {
        "i8" | "i16" | "i32" | "i64" | "u8" | "u16" | "u32" | "u64" => "bigint",
        _ if name.ends_with("Uuid") => "uuid",
        _ if name.ends_with("Ulid") => "ulid",
        _ => "string",
    }
}

impl std::fmt::Debug for HostModel {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("HostModel")
            .field("alias", &self.alias)
            .field("morph", &self.morph)
            .field("table", &self.table)
            .field("key", &self.key)
            .finish_non_exhaustive()
    }
}

impl HostModel {
    pub(crate) fn scope<M>(alias: &str) -> Self
    where
        M: SoftDeletable,
    {
        Self {
            alias: alias.to_owned(),
            morph: M::META.morph.to_owned(),
            table: M::META.table.to_owned(),
            key: M::META.key.name().to_owned(),
            basename: M::META.name.to_owned(),
            loader: None,
            key_kind: key_kind::<M::Key>(),
            connection: M::META.connection,
            deleted_at: M::DELETED_AT,
        }
    }

    pub(crate) fn taggable<M>(alias: &str) -> Self
    where
        M: Taggable,
        M::Key: Into<RefKey>,
    {
        let loader: Loader = Arc::new(|keys: Vec<crate::keys::HostKey>| {
            Box::pin(async move {
                let models = package_toolkit_for_rust_laravel::database::query::<M>()
                    .filter(col(format!("{}.{}", M::META.table, M::META.key.name())).is_in(keys))
                    .get()
                    .await?;
                Ok(models.iter().filter_map(|model| TaggableRef::of(model).ok()).collect())
            })
        });
        Self {
            loader: Some(loader),
            ..Self::scope::<M>(alias)
        }
    }

    /// The rows the host can see: not trashed, when the model soft deletes (the part of PHP's
    /// global scopes Laravel Rust can know; a host's own scopes, such as tenancy, can't apply).
    pub(crate) fn visible(&self) -> db::Condition {
        match self.deleted_at {
            Some(column) => col(format!("{}.{column}", self.table)).is_null(),
            None => db::all(Vec::<db::Condition>::new()),
        }
    }

    /// Whether a visible row with `id` exists (PHP's `find()`, which applies `SoftDeletes`).
    pub(crate) async fn exists(&self, id: crate::keys::HostKey) -> laravel::Result<bool> {
        db::table(self.table.as_str())
            .filter(col(format!("{}.{}", self.table, self.key)).eq(id))
            .filter(self.visible())
            .exists()
            .await
    }
}

/// The registered host models.
#[derive(Debug, Clone, Default)]
pub(crate) struct Hosts {
    pub scopes: Vec<HostModel>,
    pub taggables: Vec<HostModel>,
}

impl Hosts {
    /// The scope registered under `alias`.
    pub(crate) fn scope(&self, alias: &str) -> Option<&HostModel> {
        self.scopes.iter().find(|model| model.alias == alias)
    }

    /// The taggable registered under `alias`.
    pub(crate) fn taggable(&self, alias: &str) -> Option<&HostModel> {
        self.taggables.iter().find(|model| model.alias == alias)
    }

    /// The taggable with the morph name `morph`.
    pub(crate) fn taggable_by_morph(&self, morph: &str) -> Option<&HostModel> {
        self.taggables.iter().find(|model| model.morph == morph)
    }

    /// The scope with the morph name `morph`.
    pub(crate) fn scope_by_morph(&self, morph: &str) -> Option<&HostModel> {
        self.scopes.iter().find(|model| model.morph == morph)
    }

    /// Whether `name` is a registered taggable's morph name or alias.
    pub(crate) fn taggable_morph(&self, name: &str) -> Option<String> {
        self.taggables
            .iter()
            .find(|model| model.morph == name || model.alias == name)
            .map(|model| model.morph.clone())
    }

    /// The alias a scope renders as (the PHP `TagScopeResource` type): its registered alias, else
    /// its morph name.
    pub(crate) fn scope_alias(&self, morph: &str) -> String {
        self.scope_by_morph(morph)
            .map_or_else(|| morph.to_owned(), |model| model.alias.clone())
    }
}
