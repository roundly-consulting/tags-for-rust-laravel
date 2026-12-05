//! Query conditions over host models (the PHP twin's `withAnyTags`, `withAllTags`, `withoutTags`
//! and `withTagsOf` scopes, `TagScopes`). Laravel Rust has no local scopes, so each is a function
//! returning a [`Condition`] on the host model's key: `Article::query().filter(cond)`.

use laravel::db::{self, Condition, col};
use package_toolkit_for_rust_laravel::reference::ModelRef;

use crate::data::{TagInput, TagSelection};
use crate::error::TagsError;
use crate::keys::{self, TagId};
use crate::models::Tag;
use crate::support::{lookup, scope_key, tree_lock};
use crate::types::TagTypeRegistry;

/// What a tag condition matches.
#[derive(Debug, Clone, Default)]
pub struct TagFilter {
    /// The tags: models, keys or names.
    pub tags: TagSelection,
    /// The type names and keys belong to (names: else the default type).
    pub tag_type: Option<String>,
    /// Whether a hierarchical tag also matches records carrying one of its descendants.
    pub descendants: bool,
    /// The scope names are looked up in (with global tags); `None`: every scope.
    pub within: Option<ModelRef>,
    /// Whether plain strings are keys rather than names (the JSON filter's `by_id`).
    pub by_id: bool,
}

impl TagFilter {
    /// A filter on `tags`.
    pub fn new(tags: impl Into<TagSelection>) -> Self {
        Self {
            tags: tags.into(),
            ..Self::default()
        }
    }

    /// Of the type `name`.
    #[must_use]
    pub fn of_type(mut self, name: impl Into<String>) -> Self {
        self.tag_type = Some(name.into());
        self
    }

    /// Also matching descendants.
    #[must_use]
    pub const fn with_descendants(mut self) -> Self {
        self.descendants = true;
        self
    }

    /// Names looked up in `scope` (and globally).
    #[must_use]
    pub fn within(mut self, scope: ModelRef) -> Self {
        self.within = Some(scope);
        self
    }

    /// Plain strings read as keys.
    #[must_use]
    pub const fn by_id(mut self) -> Self {
        self.by_id = true;
        self
    }
}

/// A host model's key column, qualified, and its morph name.
#[derive(Debug, Clone)]
pub struct HostColumns {
    /// `{table}.{key}`.
    pub key: String,
    /// The morph name.
    pub morph: String,
}

impl HostColumns {
    /// The columns of the model `M`.
    pub fn of<M: laravel::model::Model>() -> Self {
        Self {
            key: format!("{}.{}", M::META.table, M::META.key.name()),
            morph: M::META.morph.to_owned(),
        }
    }
}

fn taggings(host: &HostColumns) -> db::Builder {
    db::table("taggables")
        .select(["taggable_id"])
        .filter(col("taggable_type").eq(host.morph.as_str()))
}

fn tagged_with(host: &HostColumns, keys: Vec<TagId>, tag_type: Option<&str>) -> db::Builder {
    taggings(host)
        .filter(col("tag_id").is_in(keys))
        .filter(tag_type.map(|name| col("type").eq(name)))
}

fn live_tags() -> db::Builder {
    db::table("tags").select(["id"]).filter(col("deleted_at").is_null())
}

fn nothing() -> Condition {
    db::any(Vec::<Condition>::new())
}

/// Records carrying any of the tags (the PHP `withAnyTags`).
///
/// # Errors
///
/// An unknown type, a model of another type, or names with no type.
pub async fn any(host: &HostColumns, filter: &TagFilter) -> Result<Condition, TagsError> {
    let mut keys: Vec<TagId> = groups(filter).await?.into_iter().flatten().collect();
    keys.sort_unstable();
    keys.dedup();
    if keys.is_empty() {
        return Ok(nothing());
    }
    Ok(col(host.key.as_str()).is_in(tagged_with(host, keys, filter.tag_type.as_deref())))
}

/// Records carrying every one of the tags (each input matched by any of its tags; the PHP
/// `withAllTags`).
///
/// # Errors
///
/// As [`any`].
pub async fn all(host: &HostColumns, filter: &TagFilter) -> Result<Condition, TagsError> {
    let groups = groups(filter).await?;
    let mut conditions = Vec::new();
    for keys in groups {
        if keys.is_empty() {
            return Ok(nothing());
        }
        conditions.push(col(host.key.as_str()).is_in(tagged_with(host, keys, filter.tag_type.as_deref())));
    }
    Ok(db::all(conditions))
}

/// Records carrying none of the tags, or no live tag at all for an empty selection (the PHP
/// `withoutTags`).
///
/// # Errors
///
/// As [`any`].
pub async fn none(host: &HostColumns, filter: &TagFilter) -> Result<Condition, TagsError> {
    if filter.tags.is_empty() {
        let name = match &filter.tag_type {
            Some(name) => Some(registry().await?.resolve(name)?.name.clone()),
            None => None,
        };
        let sub = taggings(host)
            .filter(col("tag_id").is_in(live_tags()))
            .filter(name.map(|name| col("type").eq(name)));
        return Ok(col(host.key.as_str()).is_not_in(sub));
    }
    let mut keys: Vec<TagId> = groups(filter).await?.into_iter().flatten().collect();
    keys.sort_unstable();
    keys.dedup();
    if keys.is_empty() {
        return Ok(db::all(Vec::<Condition>::new()));
    }
    Ok(col(host.key.as_str()).is_not_in(tagged_with(host, keys, filter.tag_type.as_deref())))
}

/// Records carrying any live tag of the type `name` (the PHP `withTagsOf`).
///
/// # Errors
///
/// An unknown type.
pub async fn of_type(host: &HostColumns, name: &str) -> Result<Condition, TagsError> {
    let name = registry().await?.resolve(name)?.name.clone();
    Ok(col(host.key.as_str()).is_in(
        taggings(host)
            .filter(col("type").eq(name))
            .filter(col("tag_id").is_in(live_tags())),
    ))
}

async fn registry() -> Result<std::sync::Arc<TagTypeRegistry>, TagsError> {
    Ok(crate::tags().await?.registry().clone())
}

/// The tag keys each input matches, in input order (the PHP `TagScopes::groups`).
async fn groups(filter: &TagFilter) -> Result<Vec<Vec<TagId>>, TagsError> {
    let registry = registry().await?;
    let explicit = filter
        .tag_type
        .as_deref()
        .map(|name| registry.resolve(name))
        .transpose()?;
    let mut by_input: Vec<Vec<Tag>> = vec![Vec::new(); filter.tags.tags.len()];
    let mut strings: Vec<(usize, String)> = Vec::new();
    let mut key_inputs: Vec<(usize, String)> = Vec::new();
    for (index, input) in filter.tags.tags.iter().enumerate() {
        match input.clone().normalized() {
            TagInput::Tag(tag) => {
                if let Some(explicit) = &explicit
                    && tag.tag_type != explicit.name
                {
                    return Err(TagsError::type_mismatch(&explicit.name, &tag.tag_type));
                }
                by_input[index] = vec![*tag];
            }
            TagInput::Key(key) => key_inputs.push((index, key.0)),
            TagInput::Name(name) if filter.by_id => key_inputs.push((index, name)),
            TagInput::Name(name) => strings.push((index, name)),
        }
    }
    if !key_inputs.is_empty() {
        let valid: Vec<TagId> = key_inputs.iter().filter_map(|(_, key)| keys::parse(key)).collect();
        let scope = match (&filter.within, &explicit) {
            (Some(within), explicit) if !explicit.as_ref().is_some_and(|found| found.global_only) => {
                Some(col("tags.scope_key").is_in(vec![scope_key::of(Some(within))?, scope_key::GLOBAL.to_owned()]))
            }
            _ => None,
        };
        let loaded = if valid.is_empty() {
            Vec::new()
        } else {
            Tag::query()
                .filter(Tag::live())
                .filter(Tag::id.is_in(valid))
                .filter(explicit.as_ref().map(|found| Tag::tag_type.eq(found.name.clone())))
                .filter(scope)
                .get()
                .await?
        };
        for (index, key) in &key_inputs {
            let id = keys::parse(key);
            by_input[*index] = loaded
                .iter()
                .filter(|tag| Some(&tag.id) == id.as_ref())
                .cloned()
                .collect();
        }
    }
    if !strings.is_empty() {
        let string_type = match &explicit {
            Some(found) => found.clone(),
            None => registry.default_type()?.ok_or_else(TagsError::type_required)?,
        };
        let scope_keys = match &filter.within {
            Some(within) if !string_type.global_only => {
                Some(vec![scope_key::of(Some(within))?, scope_key::GLOBAL.to_owned()])
            }
            _ => None,
        };
        let mut unique: Vec<String> = Vec::new();
        for (_, string) in &strings {
            if !unique.contains(string) {
                unique.push(string.clone());
            }
        }
        let found = lookup::all_by_strings(&string_type, scope_keys.as_deref(), &unique).await?;
        for (index, string) in &strings {
            by_input[*index] = found
                .iter()
                .find(|(input, _)| input == string)
                .map_or_default(|(_, tags)| tags.clone());
        }
    }
    let mut groups = Vec::new();
    for matched in by_input {
        let mut keys: Vec<TagId> = matched.iter().map(|tag| tag.id).collect();
        if filter.descendants {
            for tag in &matched {
                if registry
                    .find(&tag.tag_type)
                    .ok()
                    .flatten()
                    .is_some_and(|found| found.hierarchical)
                {
                    keys.extend(tree_lock::live_subtree_keys(tag).await?);
                }
            }
            keys.sort_unstable();
            keys.dedup();
        }
        groups.push(keys);
    }
    Ok(groups)
}
