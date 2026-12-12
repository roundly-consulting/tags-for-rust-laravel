use laravel::db::{Condition, col};
use laravel::model::{Changes, Draft, Faker, Hooks, IntoCreate, create, factory, model};
use laravel::time::Timestamp;
use package_toolkit_for_rust_laravel::reference::ModelRef;
use translatable_for_rust_laravel::{TranslatableApi, Translations};

use crate::error::{TagsError, framework};
use crate::keys::{self, TagId};
use crate::names;
use crate::support::scope_key;

/// A tag (`tags`): typed, global or scoped to an owner, in a materialised-path tree, with
/// per-locale names, descriptions and slugs.
///
/// Tags are soft-deleted. Laravel Rust has no global scopes, so `Tag::query()` sees every row,
/// trashed ones included; filter with [`Tag::live`] (the PHP default) or [`Tag::only_trashed`].
/// The package's own reads always apply one of them.
///
/// Write tags through the API (`tags().await?.tag_type("genre")?.make("Jazz").create()`): it
/// keeps paths, positions, slugs and usage counts consistent. A direct `create!` gets its scope
/// key and missing slugs filled in, and `type`, `scope_type` and `scope_id` never change.
#[model(hooks, table = "tags", morph = "tag")]
#[derive(PartialEq)]
pub struct Tag {
    /// The key.
    pub id: TagId,
    /// The tag type's name.
    #[column("type")]
    #[serde(rename = "type")]
    pub tag_type: String,
    /// The scope owner's morph name, for a scoped tag.
    pub scope_type: Option<String>,
    /// The scope owner's key, for a scoped tag.
    pub scope_id: Option<crate::keys::HostKey>,
    /// `{morph}#{id}` for a scoped tag, `''` for a global one: what the unique slug indexes bind.
    pub scope_key: String,
    /// The parent tag.
    pub parent_id: Option<TagId>,
    /// The ancestors' keys, root first: `/` for a root, `/1/4/` two levels down.
    pub path: String,
    /// 1 for a root.
    pub depth: i64,
    /// The order among siblings, from 0.
    pub position: i64,
    /// The name per locale.
    pub name: Translations,
    /// The description per locale.
    pub description: Option<Translations>,
    /// The slug per locale.
    pub slug: Option<Translations>,
    /// `#rrggbb`.
    pub color: Option<String>,
    /// An icon identifier or emoji.
    pub icon: Option<String>,
    /// How many records carry the tag.
    pub usage_count: i64,
    /// When the tag was created.
    pub created_at: Option<Timestamp>,
    /// When it last changed.
    pub updated_at: Option<Timestamp>,
    /// When it was deleted; `None` while it is live.
    pub deleted_at: Option<Timestamp>,
}

impl Hooks for Tag {
    // The hook is async by trait; the scope key is computed in place.
    #[allow(clippy::unused_async_trait_impl)]
    async fn creating(tag: &mut Draft<Self>) -> laravel::Result<()> {
        let scope_type = tag.get(Tag::scope_type).cloned().flatten();
        let scope_id = tag.get(Tag::scope_id).copied().flatten();
        let key = scope_key::from_columns(scope_type.as_deref(), scope_id).map_err(framework)?;
        tag.set(Tag::scope_key, key);
        let name = tag.get(Tag::name).cloned().unwrap_or_default();
        let mut slug = tag.get(Tag::slug).cloned().flatten().unwrap_or_default();
        for (locale, value) in name.iter() {
            if slug.get(locale).is_none() {
                let generated = names::slugify(value, locale);
                if !generated.is_empty() {
                    let _ = slug.set(locale, Some(&generated));
                }
            }
        }
        tag.set(Tag::slug, Some(slug));
        Ok(())
    }

    async fn updating(&mut self, changes: &Changes<Self>) -> laravel::Result<()> {
        for (column, changed) in [
            ("type", changes.has(Tag::tag_type)),
            ("scope_type", changes.has(Tag::scope_type)),
            ("scope_id", changes.has(Tag::scope_id)),
        ] {
            if changed {
                return Err(framework(TagsError::invalid_with(
                    "messages.invalid.immutable",
                    &[("attribute", column)],
                )));
            }
        }
        let key = scope_key::from_columns(self.scope_type.as_deref(), self.scope_id).map_err(framework)?;
        self.scope_key = key;
        if changes.has(Tag::name) && !changes.has(Tag::slug) {
            let before = changes.old(Tag::name).clone();
            let stable = crate::types::stable_slugs(&self.tag_type).await;
            crate::support::slugs::follow(self, &before, &Translations::new(), stable);
        }
        Ok(())
    }
}

impl Tag {
    /// The live rows: `deleted_at IS NULL` (the PHP `SoftDeletes` scope).
    pub fn live() -> Condition {
        col("tags.deleted_at").is_null()
    }

    /// The deleted rows only (the PHP `onlyTrashed()`).
    pub fn only_trashed() -> Condition {
        col("tags.deleted_at").is_not_null()
    }

    /// The tags of the type `name` (the PHP `ofType` scope).
    pub fn of_type(name: &str) -> Condition {
        col("tags.type").eq(name)
    }

    /// The tags of `scope`, plus the global ones unless `include_global` is false; `None` means
    /// global tags only (the PHP `within` scope).
    ///
    /// # Errors
    ///
    /// [`TagsError::KeyTypeMismatch`] when the scope's key isn't an integer.
    pub fn within(scope: Option<&ModelRef>, include_global: bool) -> Result<Condition, TagsError> {
        let keys = match scope {
            None => vec![scope_key::GLOBAL.to_owned()],
            Some(scope) if include_global => vec![scope_key::of(Some(scope))?, scope_key::GLOBAL.to_owned()],
            Some(scope) => vec![scope_key::of(Some(scope))?],
        };
        Ok(col("tags.scope_key").is_in(keys))
    }

    /// The global tags (the PHP `global` scope).
    pub fn global() -> Condition {
        col("tags.scope_key").eq(scope_key::GLOBAL)
    }

    /// The roots of their trees (the PHP `roots` scope).
    pub fn roots() -> Condition {
        col("tags.parent_id").is_null()
    }

    /// Every tag below `tag` in its tree, and `tag` itself with `include_self` (the PHP
    /// `descendantsOf` scope). Trashed rows included: add [`Tag::live`] for the live ones.
    pub fn descendants_of(tag: &Tag, include_self: bool) -> Condition {
        let below = crate::support::tree_lock::descendants_of(tag);
        if include_self {
            below | (col("tags.type").eq(tag.tag_type.as_str()) & Self::id.eq(tag.id))
        } else {
            below
        }
    }

    /// `query` ordered by position, then key: the order of siblings and of a flat list (the PHP
    /// `ordered` scope).
    pub fn ordered(query: laravel::db::Builder<Self>) -> laravel::db::Builder<Self> {
        query.order_by(Self::position).order_by(Self::id)
    }

    /// Whether the tag is deleted.
    pub fn trashed(&self) -> bool {
        self.deleted_at.is_some()
    }

    /// The key as text (leading zeros never appear).
    pub fn key_text(&self) -> String {
        keys::text(&self.id)
    }

    /// The raw slug of `locale` (the PHP `slugFor`).
    pub fn slug_for(&self, locale: &str) -> Option<&str> {
        self.slug.as_ref().and_then(|slug| slug.get(locale))
    }

    /// The slug map (empty when none).
    pub fn slugs(&self) -> Translations {
        self.slug.clone().unwrap_or_default()
    }

    /// The description map (empty when none).
    pub fn descriptions(&self) -> Translations {
        self.description.clone().unwrap_or_default()
    }

    /// The name in the current locale through translatable's fallback chain (`$tag->name`).
    pub fn name_text(&self) -> Option<String> {
        names::translatable().translate(&self.name)
    }

    /// The slug in the current locale through the fallback chain (`$tag->slug`).
    pub fn slug_text(&self) -> Option<String> {
        self.slug
            .as_ref()
            .and_then(|slug| names::translatable().translate(slug))
    }

    /// The description in the current locale through the fallback chain.
    pub fn description_text(&self) -> Option<String> {
        self.description
            .as_ref()
            .and_then(|description| names::translatable().translate(description))
    }

    /// The scope owner of a scoped tag.
    pub fn scope(&self) -> Option<ModelRef> {
        match (&self.scope_type, self.scope_id) {
            (Some(kind), Some(id)) if !kind.is_empty() => Some(ModelRef::new(kind.clone(), id)),
            _ => None,
        }
    }

    /// Whether the tag has no parent.
    pub fn is_root(&self) -> bool {
        self.parent_id.is_none()
    }

    /// The parent's key as text.
    pub fn parent_text(&self) -> Option<String> {
        self.parent_id.as_ref().map(keys::text)
    }

    /// The keys of the ancestors, root first (from the path).
    pub fn ancestor_keys(&self) -> Vec<String> {
        crate::support::path::ancestor_keys(&self.path)
    }

    /// The tag's type.
    ///
    /// # Errors
    ///
    /// When the type is no longer defined, or outside an application.
    pub async fn definition(&self) -> Result<std::sync::Arc<crate::TagType>, TagsError> {
        crate::tags().await?.registry().resolve(&self.tag_type)
    }

    /// The parent, when it is live.
    pub async fn parent(&self) -> Result<Option<Tag>, TagsError> {
        let Some(parent) = &self.parent_id else {
            return Ok(None);
        };
        Ok(Tag::query()
            .filter(Tag::live())
            .filter(Tag::id.eq(*parent))
            .first()
            .await?)
    }

    /// The live children, by position then key.
    pub async fn children(&self) -> Result<Vec<Tag>, TagsError> {
        Ok(Tag::query()
            .filter(Tag::live())
            .filter(Tag::parent_id.eq(Some(self.id)))
            .order_by(Tag::position)
            .order_by(Tag::id)
            .get()
            .await?)
    }

    /// The live ancestors, root first.
    pub async fn ancestors(&self) -> Result<Vec<Tag>, TagsError> {
        let keys: Vec<TagId> = self.ancestor_keys().iter().filter_map(|key| keys::parse(key)).collect();
        if keys.is_empty() {
            return Ok(Vec::new());
        }
        Ok(Tag::query()
            .filter(Tag::live())
            .filter(Tag::id.is_in(keys))
            .order_by(Tag::depth)
            .get()
            .await?)
    }

    /// The live descendants, by depth, position then key.
    pub async fn descendants(&self) -> Result<Vec<Tag>, TagsError> {
        Ok(Tag::query()
            .filter(Tag::live())
            .filter(crate::support::tree_lock::descendants_of(self))
            .order_by(Tag::depth)
            .order_by(Tag::position)
            .order_by(Tag::id)
            .get()
            .await?)
    }

    /// The live siblings, by position then key.
    pub async fn siblings(&self) -> Result<Vec<Tag>, TagsError> {
        let parent = match &self.parent_id {
            Some(parent) => Tag::parent_id.eq(Some(*parent)),
            None => Tag::parent_id.is_null(),
        };
        Ok(Tag::query()
            .filter(Tag::live())
            .filter(Tag::tag_type.eq(self.tag_type.clone()))
            .filter(Tag::scope_key.eq(self.scope_key.clone()))
            .filter(!Tag::id.eq(self.id))
            .filter(parent)
            .order_by(Tag::position)
            .order_by(Tag::id)
            .get()
            .await?)
    }

    /// The tag's taggings.
    pub async fn taggings(&self) -> Result<Vec<crate::models::Tagging>, TagsError> {
        Ok(laravel::db::table("taggables")
            .filter(col("tag_id").eq(self.id))
            .order_by("taggable_type")
            .order_by("taggable_id")
            .get()
            .await?)
    }
}

/// Builds global, root tags of the `tag` type with a random English name.
#[factory(Tag)]
pub struct TagFactory;

impl TagFactory {
    fn definition(fake: &mut Faker) -> impl IntoCreate<Tag> {
        let word = fake.word();
        let mut first = word.chars();
        let word = first.next().map_or_else(String::new, |letter| {
            letter.to_uppercase().collect::<String>() + first.as_str()
        });
        let word = format!("{word} {}", fake.number(100_i64..=999_999));
        create!(Tag {
            tag_type: "tag",
            scope_key: "",
            path: "/",
            depth: 1_i64,
            position: 0_i64,
            name: Translations::from_pairs([(names::current_locale(), word)]).unwrap_or_default(),
            usage_count: 0_i64,
        })
    }

    /// Of the type `name` (the PHP `ofType`).
    #[must_use]
    pub fn of_type(self, name: impl Into<String>) -> Self {
        let name = name.into();
        self.state(move |tag, _| tag.tag_type(&name))
    }

    /// Named `name` in the current locale (the PHP `named`).
    #[must_use]
    pub fn named(self, name: impl Into<String>) -> Self {
        let name = Translations::from_pairs([(names::current_locale(), name.into())]).unwrap_or_default();
        self.state(move |tag, _| tag.name(name.clone()))
    }

    /// Named with a locale map (the PHP `named` with an array).
    #[must_use]
    pub fn named_map(self, name: Translations) -> Self {
        self.state(move |tag, _| tag.name(name.clone()))
    }

    /// Scoped to `scope`, or global for `None` (the PHP `within`).
    ///
    /// # Errors
    ///
    /// [`TagsError::KeyTypeMismatch`] when the reference has a key that isn't an integer (the
    /// scope columns hold integers).
    pub fn within(self, scope: Option<&ModelRef>) -> Result<Self, TagsError> {
        let columns = match scope {
            Some(scope) => {
                let id = scope_key::host_key(&scope.id).ok_or_else(|| TagsError::key_type_mismatch(&scope.kind))?;
                Some((scope.kind.clone(), id))
            }
            None => None,
        };
        Ok(self.state(move |tag, _| match &columns {
            Some((kind, id)) => tag.scope_type(Some(kind.clone())).scope_id(Some(*id)),
            None => tag.scope_type(None::<String>).scope_id(None::<crate::keys::HostKey>),
        }))
    }

    /// A child of `parent`: same type and scope, the path and depth below it (the PHP `under`).
    #[must_use]
    pub fn under(self, parent: &Tag) -> Self {
        let parent = parent.clone();
        self.state(move |tag, _| {
            tag.tag_type(&parent.tag_type)
                .scope_type(parent.scope_type.clone())
                .scope_id(parent.scope_id)
                .parent_id(Some(parent.id))
                .path(crate::support::path::under(Some(&parent)))
                .depth(crate::support::path::depth_under(Some(&parent)))
        })
    }

    /// Deleted (the PHP `trashed`).
    #[must_use]
    pub fn trashed(self) -> Self {
        self.state(|tag, _| tag.deleted_at(Some(crate::support::now())))
    }
}
