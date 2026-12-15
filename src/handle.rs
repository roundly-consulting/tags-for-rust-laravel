//! The API handles (the PHP `Tags` facade, `TypeTags`, `TaggableTags`, `TagBuilder` and
//! `TagEditor`): reads run here, every write goes through the [`TagsApi`].

use std::sync::Arc;

use package_toolkit_for_rust_laravel::reference::{ModelRef, RefKey};

use crate::contract::TagsApi;
use crate::data::{
    Localized, RepairOptions, RepairReport, TagChanges, TagData, TagInput, TagMerge, TagNode, TagSelection,
    UpdateTagData,
};
use crate::enums::TagChildren;
use crate::error::TagsError;
use crate::hosts::{Taggable, TaggableRef};
use crate::keys::{self, TagKey};
use crate::models::Tag;
use crate::names;
use crate::queries::{self, PopularOn, PopularTag};
use crate::support::drafts::ensure_parent;
use crate::support::{lookup, scope_key, taggings};
use crate::types::{TagType, TagTypeBuilder, TagTypeRegistry};

/// The package's API, as the facade presents it: resolve it with [`tags()`](crate::tags).
#[derive(Clone)]
pub struct Tags {
    api: Arc<dyn TagsApi>,
}

impl std::fmt::Debug for Tags {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.debug_struct("Tags").finish_non_exhaustive()
    }
}

impl Tags {
    /// The handle over `api`.
    pub fn new(api: Arc<dyn TagsApi>) -> Self {
        Self { api }
    }

    /// The contract behind the handle.
    pub fn api(&self) -> &Arc<dyn TagsApi> {
        &self.api
    }

    /// The type registry.
    pub fn registry(&self) -> &Arc<TagTypeRegistry> {
        self.api.registry()
    }

    /// Defines a tag type (the PHP `Tags::define()`).
    ///
    /// # Errors
    ///
    /// An invalid name, or a type defined twice.
    #[track_caller]
    pub fn define(&self, name: &str, rules: impl FnOnce(TagTypeBuilder) -> TagTypeBuilder) -> Result<(), TagsError> {
        let location = std::panic::Location::caller();
        let file = location.file().rsplit(['/', '\\']).next().unwrap_or(location.file());
        self.registry()
            .define_as(name, format!("{file}:{}", location.line()), rules)
    }

    /// Adjusts a type wherever it is defined (the PHP `Tags::extend()`).
    ///
    /// # Errors
    ///
    /// An invalid name.
    pub fn extend(
        &self,
        name: &str,
        adjust: impl Fn(TagTypeBuilder) -> TagTypeBuilder + Send + Sync + 'static,
    ) -> Result<(), TagsError> {
        self.registry().extend(name, adjust)
    }

    /// Every type, by name.
    ///
    /// # Errors
    ///
    /// The first type whose rules are invalid.
    pub fn types(&self) -> Result<Vec<Arc<TagType>>, TagsError> {
        self.registry().all()
    }

    /// The handle on the tags of type `name` (the PHP `Tags::type()`).
    ///
    /// # Errors
    ///
    /// An unknown type.
    pub fn tag_type(&self, name: &str) -> Result<TypeTags, TagsError> {
        Ok(TypeTags {
            api: self.api.clone(),
            tag_type: self.registry().resolve(name)?,
            scope: None,
            include_global: true,
        })
    }

    /// The live tag with the key `key`.
    pub async fn find(&self, key: &str) -> Result<Option<Tag>, TagsError> {
        let Some(id) = keys::parse(key) else {
            return Ok(None);
        };
        Ok(Tag::query().filter(Tag::live()).filter(Tag::id.eq(id)).first().await?)
    }

    /// The live tag with the key `key`, or an error.
    ///
    /// # Errors
    ///
    /// [`TagsError::NotFound`] naming the key.
    pub async fn find_or_fail(&self, key: &str) -> Result<Tag, TagsError> {
        self.find(key).await?.ok_or_else(|| TagsError::not_found_key(key))
    }

    /// Keys from strings or integers, always read as keys (the PHP `Tags::keys()`).
    pub fn keys<K: ToString>(&self, keys: impl IntoIterator<Item = K>) -> Vec<TagKey> {
        TagKey::many(keys)
    }

    /// The handle on a record's tags (the PHP `Tags::for()`).
    ///
    /// # Errors
    ///
    /// A key that isn't an integer, or [`TagsError::UnregisteredModel`] when `M` isn't registered
    /// with `TagsServiceProvider::taggable::<M>()`: its hard deletes would leave taggings behind.
    pub fn for_model<M>(&self, model: &M) -> Result<TaggableTags, TagsError>
    where
        M: Taggable,
        M::Key: Into<RefKey>,
    {
        self.for_registered(TaggableRef::of(model)?)
    }

    /// `model`'s reference, refused when its model isn't registered.
    fn registered<M>(&self, model: &M) -> Result<TaggableRef, TagsError>
    where
        M: Taggable,
        M::Key: Into<RefKey>,
    {
        let taggable = TaggableRef::of(model)?;
        self.registry().ensure_taggable(&taggable)?;
        Ok(taggable)
    }

    /// The handle on a registered record's tags.
    pub(crate) fn for_registered(&self, taggable: TaggableRef) -> Result<TaggableTags, TagsError> {
        self.registry().ensure_taggable(&taggable)?;
        Ok(self.for_taggable(taggable))
    }

    /// The handle on a record's tags, from its reference.
    pub fn for_taggable(&self, taggable: TaggableRef) -> TaggableTags {
        TaggableTags {
            api: self.api.clone(),
            taggable,
        }
    }

    /// The live ancestors of each tag, root first, in one query (the PHP `Tags::loadAncestors()`).
    pub async fn load_ancestors(&self, tags: &[Tag]) -> Result<Vec<Vec<Tag>>, TagsError> {
        queries::ancestors_of(tags).await
    }

    /// Attaches tags to `model`.
    ///
    /// # Errors
    ///
    /// As [`AttachTags`](crate::actions::AttachTags).
    pub async fn attach<M>(
        &self,
        model: &M,
        tags: impl Into<TagSelection>,
        tag_type: Option<&str>,
    ) -> Result<TagChanges, TagsError>
    where
        M: Taggable,
        M::Key: Into<RefKey>,
    {
        self.api.attach(&self.registered(model)?, tags.into(), tag_type).await
    }

    /// Detaches tags from `model`.
    ///
    /// # Errors
    ///
    /// As [`DetachTags`](crate::actions::DetachTags).
    pub async fn detach<M>(
        &self,
        model: &M,
        tags: impl Into<TagSelection>,
        tag_type: Option<&str>,
    ) -> Result<TagChanges, TagsError>
    where
        M: Taggable,
        M::Key: Into<RefKey>,
    {
        self.api.detach(&self.registered(model)?, tags.into(), tag_type).await
    }

    /// Replaces `model`'s tags of one type.
    ///
    /// # Errors
    ///
    /// As [`SyncTags`](crate::actions::SyncTags).
    pub async fn sync<M>(
        &self,
        model: &M,
        tags: impl Into<TagSelection>,
        tag_type: Option<&str>,
    ) -> Result<TagChanges, TagsError>
    where
        M: Taggable,
        M::Key: Into<RefKey>,
    {
        self.api.sync(&self.registered(model)?, tags.into(), tag_type).await
    }

    /// Removes `model`'s tags, of one type or all.
    ///
    /// # Errors
    ///
    /// As [`ClearTags`](crate::actions::ClearTags).
    pub async fn clear<M>(&self, model: &M, tag_type: Option<&str>) -> Result<TagChanges, TagsError>
    where
        M: Taggable,
        M::Key: Into<RefKey>,
    {
        self.api.clear(&self.registered(model)?, tag_type).await
    }

    /// Removes every tagging of the deleted `model`.
    ///
    /// # Errors
    ///
    /// A database failure.
    pub async fn clear_deleted<M>(&self, model: &M) -> Result<TagChanges, TagsError>
    where
        M: Taggable,
        M::Key: Into<RefKey>,
    {
        self.api.clear_deleted(&TaggableRef::of(model)?).await
    }

    /// Repairs drifted data.
    ///
    /// # Errors
    ///
    /// A database failure.
    pub async fn repair(&self, options: RepairOptions) -> Result<RepairReport, TagsError> {
        self.api.repair(options).await
    }
}

/// The tags of one type, global or in one scope (the PHP `TypeTags`).
#[derive(Clone)]
pub struct TypeTags {
    api: Arc<dyn TagsApi>,
    tag_type: Arc<TagType>,
    scope: Option<ModelRef>,
    include_global: bool,
}

impl std::fmt::Debug for TypeTags {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("TypeTags")
            .field("type", &self.tag_type.name)
            .field("scope", &self.scope)
            .field("include_global", &self.include_global)
            .finish_non_exhaustive()
    }
}

impl TypeTags {
    /// The handle in `scope` (`None`: global); reads also see global tags unless
    /// `include_global` is off.
    #[must_use]
    pub fn within(&self, scope: Option<&ModelRef>, include_global: bool) -> Self {
        Self {
            scope: scope.cloned(),
            include_global,
            ..self.clone()
        }
    }

    /// The type.
    pub fn definition(&self) -> &Arc<TagType> {
        &self.tag_type
    }

    /// A builder for a new tag named `name`.
    pub fn make(&self, name: impl Into<Localized>) -> TagBuilder {
        TagBuilder {
            handle: self.clone(),
            data: TagData::new(name),
            error: None,
        }
    }

    /// Creates a tag.
    ///
    /// # Errors
    ///
    /// As [`CreateTag`](crate::actions::CreateTag).
    pub async fn create(&self, data: TagData) -> Result<Tag, TagsError> {
        self.api
            .create_tag(&self.tag_type.name, data, self.scope.as_ref())
            .await
    }

    /// Finds a tag by name, or creates it.
    ///
    /// # Errors
    ///
    /// As [`FindOrCreateTag`](crate::actions::FindOrCreateTag).
    pub async fn find_or_create(&self, data: impl Into<TagData>) -> Result<Tag, TagsError> {
        self.api
            .find_or_create_tag(&self.tag_type.name, data.into(), self.scope.as_ref())
            .await
    }

    /// An editor for `tag`.
    ///
    /// # Errors
    ///
    /// A tag of another type or scope.
    pub fn edit(&self, tag: &Tag) -> Result<TagEditor, TagsError> {
        self.ensure_writable(tag)?;
        Ok(TagEditor {
            handle: self.clone(),
            tag: tag.clone(),
            data: UpdateTagData::new(),
            error: None,
        })
    }

    /// Changes `tag`.
    ///
    /// # Errors
    ///
    /// A tag of another type or scope, or as [`UpdateTag`](crate::actions::UpdateTag).
    pub async fn update(&self, tag: &Tag, data: UpdateTagData) -> Result<Tag, TagsError> {
        self.ensure_writable(tag)?;
        self.api.update_tag(tag, data).await
    }

    /// Renames `tag`.
    ///
    /// # Errors
    ///
    /// As [`update`](Self::update).
    pub async fn rename(&self, tag: &Tag, name: impl Into<Localized>) -> Result<Tag, TagsError> {
        self.update(tag, UpdateTagData::new().name(name)).await
    }

    /// Moves `tag` under `under` (`None`: a root), at `position`.
    ///
    /// # Errors
    ///
    /// Tags of another type or scope, or as [`MoveTag`](crate::actions::MoveTag).
    pub async fn move_to(&self, tag: &Tag, under: Option<&Tag>, position: Option<i64>) -> Result<Tag, TagsError> {
        self.ensure_writable(tag)?;
        if let Some(under) = under {
            self.ensure_writable(under)?;
        }
        self.api.move_tag(tag, under, position).await
    }

    /// Orders the children of `parent` (`None`: the roots).
    ///
    /// # Errors
    ///
    /// A parent of another type or scope, or as [`ReorderTags`](crate::actions::ReorderTags).
    pub async fn reorder(&self, parent: Option<&Tag>, order: Vec<TagInput>) -> Result<Vec<Tag>, TagsError> {
        if let Some(parent) = parent {
            self.ensure_writable(parent)?;
        }
        self.api
            .reorder_tags(&self.tag_type.name, self.scope.as_ref(), parent, order)
            .await
    }

    /// Deletes `tag`.
    ///
    /// # Errors
    ///
    /// A tag of another type or scope, or as [`DeleteTag`](crate::actions::DeleteTag).
    pub async fn delete(&self, tag: &Tag, children: TagChildren) -> Result<Tag, TagsError> {
        self.ensure_writable(tag)?;
        self.api.delete_tag(tag, children).await
    }

    /// Merges `from` into `into`.
    ///
    /// # Errors
    ///
    /// Tags of another type or scope, or as [`MergeTag`](crate::actions::MergeTag).
    pub async fn merge(&self, from: &Tag, into: &Tag, children: TagChildren) -> Result<TagMerge, TagsError> {
        self.ensure_writable(from)?;
        if into.tag_type != self.tag_type.name {
            return Err(TagsError::type_mismatch(&self.tag_type.name, &into.tag_type));
        }
        if !self.is_readable(into)? {
            return Err(TagsError::scope_mismatch_read(&into.slug_text().unwrap_or_default()));
        }
        self.api.merge_tag(from, into, children).await
    }

    /// Restores the deleted `tag`.
    ///
    /// # Errors
    ///
    /// A tag of another type or scope, or as [`RestoreTag`](crate::actions::RestoreTag).
    pub async fn restore(&self, tag: &Tag) -> Result<Tag, TagsError> {
        self.ensure_writable(tag)?;
        self.api.restore_tag(tag).await
    }

    /// The live tag `tag` names: a model, a key or a name, in the readable scopes.
    pub async fn find(&self, tag: impl Into<TagInput>) -> Result<Option<Tag>, TagsError> {
        let keys = self.read_scope_keys()?;
        match tag.into().normalized() {
            TagInput::Tag(tag) => {
                if !self.is_readable(&tag)? {
                    return Ok(None);
                }
                self.by_key(&tag.key_text()).await
            }
            TagInput::Key(key) => self.by_key(&key.0).await,
            TagInput::Name(name) => {
                let mut found = lookup::by_strings(&self.tag_type, &keys, std::slice::from_ref(&name), false).await?;
                Ok(found.pop().map(|(_, tag)| tag))
            }
        }
    }

    async fn by_key(&self, key: &str) -> Result<Option<Tag>, TagsError> {
        let Some(id) = keys::parse(key) else {
            return Ok(None);
        };
        Ok(self.query()?.filter(Tag::id.eq(id)).first().await?)
    }

    /// As [`find`](Self::find), or an error.
    ///
    /// # Errors
    ///
    /// [`TagsError::NotFound`]: naming the name for a name, generic otherwise.
    pub async fn find_or_fail(&self, tag: impl Into<TagInput>) -> Result<Tag, TagsError> {
        let input = tag.into();
        let named = match input.clone().normalized() {
            TagInput::Name(name) => Some(name),
            _ => None,
        };
        match self.find(input).await? {
            Some(tag) => Ok(tag),
            None => Err(match named {
                Some(name) => TagsError::not_found_name(&name, &self.tag_type.name),
                None => TagsError::not_found(),
            }),
        }
    }

    /// The deleted tag `tag` names, in the write scope.
    pub async fn find_trashed(&self, tag: impl Into<TagInput>) -> Result<Option<Tag>, TagsError> {
        let write = self.write_scope_key()?;
        let query = Tag::query()
            .filter(Tag::only_trashed())
            .filter(Tag::tag_type.eq(self.tag_type.name.clone()))
            .filter(Tag::scope_key.eq(write.clone()));
        let key = match tag.into().normalized() {
            TagInput::Tag(tag) => Some(tag.key_text()),
            TagInput::Key(key) => Some(key.0),
            TagInput::Name(name) => {
                let mut found = lookup::by_strings(&self.tag_type, &[write], &[name], true).await?;
                return Ok(found.pop().map(|(_, tag)| tag));
            }
        };
        let Some(id) = key.as_deref().and_then(keys::parse) else {
            return Ok(None);
        };
        Ok(query.filter(Tag::id.eq(id)).first().await?)
    }

    /// The live tags with these keys, in key order given; unknown keys are skipped.
    pub async fn find_many<K: ToString>(&self, keys: impl IntoIterator<Item = K>) -> Result<Vec<Tag>, TagsError> {
        let mut valid: Vec<String> = Vec::new();
        for key in keys {
            let key = key.to_string();
            if keys::is_tag_key(&key) {
                let canonical = keys::canonical(&key);
                if !valid.contains(&canonical) {
                    valid.push(canonical);
                }
            }
        }
        if valid.is_empty() {
            return Ok(Vec::new());
        }
        let ids: Vec<_> = valid.iter().filter_map(|key| keys::parse(key)).collect();
        let found = self.query()?.filter(Tag::id.is_in(ids)).get().await?;
        Ok(valid
            .iter()
            .filter_map(|key| found.iter().find(|tag| tag.key_text() == *key).cloned())
            .collect())
    }

    /// Every live tag, by position then key.
    pub async fn all(&self) -> Result<Vec<Tag>, TagsError> {
        Ok(self.query()?.order_by(Tag::position).order_by(Tag::id).get().await?)
    }

    /// The live roots, by position then key.
    pub async fn roots(&self) -> Result<Vec<Tag>, TagsError> {
        Ok(self
            .query()?
            .filter(Tag::parent_id.is_null())
            .order_by(Tag::position)
            .order_by(Tag::id)
            .get()
            .await?)
    }

    /// The most used tags `on` a taggable, each with its live count there (the PHP
    /// `popular(on:)`'s `taggables_count`).
    pub async fn popular_with_counts(&self, limit: Option<i64>, on: &PopularOn) -> Result<Vec<PopularTag>, TagsError> {
        queries::popular_with_counts(&self.tag_type, &self.read_scope_keys()?, limit, on).await
    }

    /// The forest, or the subtree of `root`.
    ///
    /// # Errors
    ///
    /// [`TagsError::NotFound`] for a root this handle can't read.
    pub async fn tree(&self, root: Option<&Tag>) -> Result<Vec<TagNode>, TagsError> {
        if let Some(root) = root
            && !self.is_readable(root)?
        {
            return Err(TagsError::not_found());
        }
        queries::tree(&self.tag_type, &self.read_scope_keys()?, root).await
    }

    /// Suggestions for `term` (prefix matches first, then names containing it).
    pub async fn suggest(&self, term: &str, limit: Option<i64>) -> Result<Vec<Tag>, TagsError> {
        queries::suggest(&self.tag_type, &self.read_scope_keys()?, term, limit).await
    }

    /// The most used tags, overall or `on` one taggable model.
    pub async fn popular(&self, limit: Option<i64>, on: Option<&PopularOn>) -> Result<Vec<Tag>, TagsError> {
        queries::popular(&self.tag_type, &self.read_scope_keys()?, limit, on).await
    }

    /// The live tags this handle reads, unordered.
    ///
    /// # Errors
    ///
    /// A scope with a key that isn't an integer.
    pub fn query(&self) -> Result<laravel::db::Builder<Tag>, TagsError> {
        Ok(Tag::query()
            .filter(Tag::live())
            .filter(Tag::tag_type.eq(self.tag_type.name.clone()))
            .filter(laravel::db::col("tags.scope_key").is_in(self.read_scope_keys()?)))
    }

    /// The scope key writes go to.
    ///
    /// # Errors
    ///
    /// A scope with a key that isn't an integer.
    pub fn write_scope_key(&self) -> Result<String, TagsError> {
        scope_key::of(self.scope.as_ref())
    }

    /// The scope keys reads see.
    ///
    /// # Errors
    ///
    /// A scope with a key that isn't an integer.
    pub fn read_scope_keys(&self) -> Result<Vec<String>, TagsError> {
        if self.scope.is_none() || self.tag_type.global_only {
            return Ok(vec![scope_key::GLOBAL.to_owned()]);
        }
        scope_key::readable(self.scope.as_ref(), self.include_global)
    }

    /// Refuses a tag of another type or scope than writes go to.
    ///
    /// # Errors
    ///
    /// [`TagsError::TypeMismatch`] or [`TagsError::ScopeMismatch`].
    pub fn ensure_writable(&self, tag: &Tag) -> Result<(), TagsError> {
        if tag.tag_type != self.tag_type.name {
            return Err(TagsError::type_mismatch(&self.tag_type.name, &tag.tag_type));
        }
        if tag.scope_key != self.write_scope_key()? {
            return Err(TagsError::scope_mismatch_write(&tag.slug_text().unwrap_or_default()));
        }
        Ok(())
    }

    fn is_readable(&self, tag: &Tag) -> Result<bool, TagsError> {
        Ok(tag.tag_type == self.tag_type.name && self.read_scope_keys()?.contains(&tag.scope_key))
    }
}

/// A new tag, built step by step (the PHP `TagBuilder`): each setter validates at once, the first
/// error surfaces from [`create`](Self::create) or [`find_or_create`](Self::find_or_create).
#[derive(Debug, Clone)]
pub struct TagBuilder {
    handle: TypeTags,
    data: TagData,
    error: Option<TagsError>,
}

impl TagBuilder {
    fn check(mut self, result: Result<(), TagsError>) -> Self {
        if let Err(error) = result
            && self.error.is_none()
        {
            self.error = Some(error);
        }
        self
    }

    /// The description.
    #[must_use]
    pub fn description(mut self, description: impl Into<Localized>) -> Self {
        let description = description.into();
        let checked = names::description(Some(&description)).map(|_| ());
        self.data.description = Some(description);
        self.check(checked)
    }

    /// Manual slugs (curated types).
    #[must_use]
    pub fn slug(mut self, slug: impl Into<Localized>) -> Self {
        let slug = slug.into();
        let checked = names::slug(Some(&slug)).map(|_| ());
        self.data.slug = Some(slug);
        self.check(checked)
    }

    /// The colour (`None` clears it).
    #[must_use]
    pub fn color(mut self, color: Option<&str>) -> Self {
        match names::color(color) {
            Ok(color) => {
                self.data.color = color;
                self
            }
            Err(error) => self.check(Err(error)),
        }
    }

    /// The icon (`None` clears it).
    #[must_use]
    pub fn icon(mut self, icon: Option<&str>) -> Self {
        match names::icon(icon) {
            Ok(icon) => {
                self.data.icon = icon;
                self
            }
            Err(error) => self.check(Err(error)),
        }
    }

    /// Under `parent` (`None`: a root).
    #[must_use]
    pub fn under(mut self, parent: Option<&Tag>) -> Self {
        let checked = match (parent, self.handle.write_scope_key()) {
            (Some(parent), Ok(key)) => ensure_parent(&self.handle.tag_type, &key, parent),
            (Some(_), Err(error)) => Err(error),
            (None, _) => Ok(()),
        };
        self.data.parent = Some(parent.cloned());
        self.check(checked)
    }

    /// At `position` among its siblings.
    #[must_use]
    pub fn position(mut self, position: Option<i64>) -> Self {
        let checked = names::position(position).map(|_| ());
        self.data.position = position;
        self.check(checked)
    }

    /// The data built so far.
    pub fn data(&self) -> &TagData {
        &self.data
    }

    /// Creates the tag.
    ///
    /// # Errors
    ///
    /// The first setter error, or as [`TypeTags::create`].
    pub async fn create(self) -> Result<Tag, TagsError> {
        if let Some(error) = self.error {
            return Err(error);
        }
        self.handle.create(self.data).await
    }

    /// Finds the tag by name, or creates it.
    ///
    /// # Errors
    ///
    /// The first setter error, or as [`TypeTags::find_or_create`].
    pub async fn find_or_create(self) -> Result<Tag, TagsError> {
        if let Some(error) = self.error {
            return Err(error);
        }
        self.handle.find_or_create(self.data).await
    }
}

/// Changes to one tag, built step by step (the PHP `TagEditor`).
#[derive(Debug, Clone)]
pub struct TagEditor {
    handle: TypeTags,
    tag: Tag,
    data: UpdateTagData,
    error: Option<TagsError>,
}

impl TagEditor {
    fn check(mut self, result: Result<(), TagsError>) -> Self {
        if let Err(error) = result
            && self.error.is_none()
        {
            self.error = Some(error);
        }
        self
    }

    /// Renames.
    #[must_use]
    pub fn name(mut self, name: impl Into<Localized>) -> Self {
        self.data.name = Some(name.into());
        self
    }

    /// Changes the description (`None` clears it).
    #[must_use]
    pub fn description(mut self, description: Option<Localized>) -> Self {
        let checked = names::description(description.as_ref()).map(|_| ());
        self.data.description = Some(description);
        self.check(checked)
    }

    /// Sets manual slugs.
    #[must_use]
    pub fn slug(mut self, slug: impl Into<Localized>) -> Self {
        let slug = slug.into();
        let checked = names::slug(Some(&slug)).map(|_| ());
        self.data.slug = Some(slug);
        self.check(checked)
    }

    /// Changes the colour (`None` clears it).
    #[must_use]
    pub fn color(mut self, color: Option<&str>) -> Self {
        match names::color(color) {
            Ok(color) => {
                self.data.color = Some(color);
                self
            }
            Err(error) => self.check(Err(error)),
        }
    }

    /// Changes the icon (`None` clears it).
    #[must_use]
    pub fn icon(mut self, icon: Option<&str>) -> Self {
        match names::icon(icon) {
            Ok(icon) => {
                self.data.icon = Some(icon);
                self
            }
            Err(error) => self.check(Err(error)),
        }
    }

    /// Saves the changes.
    ///
    /// # Errors
    ///
    /// The first setter error, or as [`TypeTags::update`].
    pub async fn save(self) -> Result<Tag, TagsError> {
        if let Some(error) = self.error {
            return Err(error);
        }
        self.handle.update(&self.tag, self.data).await
    }
}

/// One record's tags (the PHP `TaggableTags`).
#[derive(Clone)]
pub struct TaggableTags {
    api: Arc<dyn TagsApi>,
    taggable: TaggableRef,
}

impl std::fmt::Debug for TaggableTags {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("TaggableTags")
            .field("taggable", &self.taggable)
            .finish_non_exhaustive()
    }
}

impl TaggableTags {
    /// The record.
    pub fn model(&self) -> &TaggableRef {
        &self.taggable
    }

    /// Attaches tags.
    ///
    /// # Errors
    ///
    /// As [`AttachTags`](crate::actions::AttachTags).
    pub async fn attach(&self, tags: impl Into<TagSelection>, tag_type: Option<&str>) -> Result<TagChanges, TagsError> {
        self.api.attach(&self.taggable, tags.into(), tag_type).await
    }

    /// Detaches tags.
    ///
    /// # Errors
    ///
    /// As [`DetachTags`](crate::actions::DetachTags).
    pub async fn detach(&self, tags: impl Into<TagSelection>, tag_type: Option<&str>) -> Result<TagChanges, TagsError> {
        self.api.detach(&self.taggable, tags.into(), tag_type).await
    }

    /// Replaces the tags of one type.
    ///
    /// # Errors
    ///
    /// As [`SyncTags`](crate::actions::SyncTags).
    pub async fn sync(&self, tags: impl Into<TagSelection>, tag_type: Option<&str>) -> Result<TagChanges, TagsError> {
        self.api.sync(&self.taggable, tags.into(), tag_type).await
    }

    /// Removes the tags, of one type or all.
    ///
    /// # Errors
    ///
    /// As [`ClearTags`](crate::actions::ClearTags).
    pub async fn clear(&self, tag_type: Option<&str>) -> Result<TagChanges, TagsError> {
        self.api.clear(&self.taggable, tag_type).await
    }

    /// The live tags the record carries, by position then key.
    pub async fn all(&self) -> Result<Vec<Tag>, TagsError> {
        self.carried(None).await
    }

    async fn carried(&self, tag_type: Option<&str>) -> Result<Vec<Tag>, TagsError> {
        let keys = laravel::db::table("taggables")
            .select(["tag_id"])
            .filter(laravel::db::col("taggable_type").eq(self.taggable.morph()))
            .filter(laravel::db::col("taggable_id").eq(self.taggable.id));
        Ok(Tag::query()
            .filter(Tag::live())
            .filter(laravel::db::col("tags.id").is_in(keys))
            .filter(tag_type.map(|name| Tag::tag_type.eq(name.to_owned())))
            .order_by(Tag::position)
            .order_by(Tag::id)
            .get()
            .await?)
    }

    /// The live tags of one type.
    ///
    /// # Errors
    ///
    /// An unknown type.
    pub async fn of(&self, tag_type: &str) -> Result<Vec<Tag>, TagsError> {
        let name = self.api.registry().resolve(tag_type)?.name.clone();
        self.carried(Some(&name)).await
    }

    /// The first live tag of one type.
    ///
    /// # Errors
    ///
    /// An unknown type.
    pub async fn one(&self, tag_type: &str) -> Result<Option<Tag>, TagsError> {
        Ok(self.of(tag_type).await?.into_iter().next())
    }

    /// Whether the record carries the tag: a model, a key or a name in any chain locale.
    ///
    /// # Errors
    ///
    /// An unknown type.
    pub async fn has(&self, tag: impl Into<TagInput>, tag_type: Option<&str>) -> Result<bool, TagsError> {
        let tags = match tag_type {
            Some(name) => self.of(name).await?,
            None => self.all().await?,
        };
        Ok(carries(&tags, tag.into()))
    }

    /// Whether the record carries any of the tags.
    ///
    /// # Errors
    ///
    /// An unknown type.
    pub async fn has_any(&self, tags: impl Into<TagSelection>, tag_type: Option<&str>) -> Result<bool, TagsError> {
        let carried = match tag_type {
            Some(name) => self.of(name).await?,
            None => self.all().await?,
        };
        Ok(tags.into().tags.into_iter().any(|tag| carries(&carried, tag)))
    }

    /// Whether the record carries every one of the tags.
    ///
    /// # Errors
    ///
    /// An unknown type.
    pub async fn has_all(&self, tags: impl Into<TagSelection>, tag_type: Option<&str>) -> Result<bool, TagsError> {
        let carried = match tag_type {
            Some(name) => self.of(name).await?,
            None => self.all().await?,
        };
        Ok(tags.into().tags.into_iter().all(|tag| carries(&carried, tag)))
    }

    /// Live tags of `tag_type` with these keys, in the record's creation scope (and global).
    ///
    /// # Errors
    ///
    /// An unknown type.
    pub async fn find_many<K: ToString>(
        &self,
        keys: impl IntoIterator<Item = K>,
        tag_type: &str,
    ) -> Result<Vec<Tag>, TagsError> {
        let found = self.api.registry().resolve(tag_type)?;
        let handle = Tags::new(self.api.clone())
            .tag_type(&found.name)?
            .within(taggings::creation_scope(&self.taggable, &found), true);
        handle.find_many(keys).await
    }
}

/// Whether `tags` holds the tag `input` names (the PHP `TaggableTags::has`).
fn carries(tags: &[Tag], input: TagInput) -> bool {
    match input.normalized() {
        TagInput::Tag(tag) => tags.iter().any(|carried| carried.key_text() == tag.key_text()),
        TagInput::Key(key) => {
            let key = keys::canonical(&key.0);
            tags.iter().any(|carried| carried.key_text() == key)
        }
        TagInput::Name(name) => {
            let Some(name) = names::normalize_or_none(&name) else {
                return false;
            };
            let chain = names::chain();
            tags.iter().any(|carried| {
                chain.iter().any(|locale| {
                    carried
                        .slug_for(locale)
                        .is_some_and(|slug| slug == names::slugify(&name, locale))
                })
            })
        }
    }
}

impl From<&str> for TagData {
    fn from(name: &str) -> Self {
        Self::new(name)
    }
}

impl From<String> for TagData {
    fn from(name: String) -> Self {
        Self::new(name)
    }
}

impl From<Localized> for TagData {
    fn from(name: Localized) -> Self {
        Self::new(name)
    }
}

impl<const N: usize> From<[(&str, &str); N]> for TagData {
    fn from(names: [(&str, &str); N]) -> Self {
        Self::new(names)
    }
}
