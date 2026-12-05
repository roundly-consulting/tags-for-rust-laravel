//! The API's JSON (the PHP twin's `TagResource`, `TagSummaryResource`, `TagNodeResource`,
//! `TagTypeResource` and `TagScopeResource`). No resource carries a type path: a scope renders as
//! `{id, type: alias}` through the toolkit's swappable reference renderer (role `tags.scope`).

use laravel::time::Timestamp;
use package_toolkit_for_rust_laravel::reference::{self, ModelRef, RefKey};
use serde::Serialize;
use serde_json::{Value, json};
use translatable_for_rust_laravel::Translations;

use crate::data::TagNode;
use crate::error::TagsError;
use crate::hosts::Hosts;
use crate::http::access::Access;
use crate::keys::TagId;
use crate::models::Tag;
use crate::support::scope_key;
use crate::types::{TagType, TagTypeRegistry};

/// The reference role a tag's scope renders under.
pub const SCOPE_ROLE: &str = "tags.scope";

/// A moment as Carbon's `toIso8601String()` writes UTC.
fn iso8601(moment: Timestamp) -> String {
    moment.strftime("%Y-%m-%dT%H:%M:%S+00:00").to_string()
}

/// A translation map as PHP encodes it: an object, or `[]` when empty.
fn translations(map: Option<&Translations>) -> Value {
    match map {
        Some(map) if !map.is_empty() => serde_json::to_value(map).unwrap_or(Value::Null),
        _ => json!([]),
    }
}

/// `TagTypeResource`.
#[derive(Debug, Serialize)]
pub(crate) struct TagTypeResource {
    name: String,
    label: String,
    hierarchical: bool,
    max_depth: Option<i64>,
    max: Option<i64>,
    curated: bool,
}

impl TagTypeResource {
    pub(crate) fn of(tag_type: &TagType) -> Self {
        Self {
            name: tag_type.name.clone(),
            label: tag_type.label(),
            hierarchical: tag_type.hierarchical,
            max_depth: tag_type.max_depth,
            max: tag_type.max,
            curated: tag_type.curated,
        }
    }
}

/// `TagSummaryResource`.
#[derive(Debug, Serialize)]
pub(crate) struct TagSummaryResource {
    id: TagId,
    #[serde(rename = "type")]
    tag_type: String,
    name: Option<String>,
    slug: Option<String>,
    color: Option<String>,
    icon: Option<String>,
    depth: i64,
}

impl TagSummaryResource {
    pub(crate) fn of(tag: &Tag) -> Self {
        Self {
            id: tag.id,
            tag_type: tag.tag_type.clone(),
            name: tag.name_text(),
            slug: tag.slug_text(),
            color: tag.color.clone(),
            icon: tag.icon.clone(),
            depth: tag.depth,
        }
    }
}

/// `TagNodeResource`.
#[derive(Debug, Serialize)]
pub(crate) struct TagNodeResource {
    #[serde(flatten)]
    summary: TagSummaryResource,
    parent_id: Option<TagId>,
    position: i64,
    children: Vec<TagNodeResource>,
}

impl TagNodeResource {
    pub(crate) fn of(node: &TagNode) -> Self {
        Self {
            summary: TagSummaryResource::of(&node.tag),
            parent_id: node.tag.parent_id,
            position: node.tag.position,
            children: node.children.iter().map(Self::of).collect(),
        }
    }
}

/// `TagResource`.
#[derive(Debug, Serialize)]
pub(crate) struct TagResource {
    id: TagId,
    #[serde(rename = "type")]
    tag_type: String,
    name: Option<String>,
    slug: Option<String>,
    description: Option<String>,
    color: Option<String>,
    icon: Option<String>,
    parent_id: Option<TagId>,
    depth: i64,
    position: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    usage_count: Option<i64>,
    scope: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    ancestors: Option<Vec<TagSummaryResource>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    translations: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    deleted_at: Option<String>,
    created_at: Option<String>,
    updated_at: Option<String>,
}

/// What a response shares with its resources (the PHP request attributes `tags.request_scope`
/// and `tags.include_translations`).
pub(crate) struct Render<'a, 'r> {
    pub(crate) access: &'a Access<'r>,
    pub(crate) registry: &'a TagTypeRegistry,
    pub(crate) hosts: &'a Hosts,
    pub(crate) request_scope: Option<&'a ModelRef>,
    pub(crate) translations: bool,
}

impl Render<'_, '_> {
    /// Whether the user manages `tag` (the PHP `TagResource::managedBy`).
    async fn manages(&self, tag: &Tag) -> Result<bool, TagsError> {
        let Some(tag_type) = self.registry.find(&tag.tag_type).ok().flatten() else {
            return Ok(false);
        };
        if tag.scope_key == scope_key::GLOBAL {
            return Ok(self.access.can_manage(&tag_type, None).await);
        }
        let requested = self
            .request_scope
            .filter(|scope| scope_key::of(Some(scope)).ok().as_deref() == Some(tag.scope_key.as_str()))
            .cloned();
        let owner = match requested {
            Some(owner) => Some(owner),
            None => self.live_scope(tag).await?,
        };
        Ok(match owner {
            Some(owner) => self.access.can_manage(&tag_type, Some(&owner)).await,
            None => false,
        })
    }

    /// The tag's scope, when its model is registered and still exists.
    async fn live_scope(&self, tag: &Tag) -> Result<Option<ModelRef>, TagsError> {
        let Some(scope) = tag.scope() else {
            return Ok(None);
        };
        let Some(model) = self.hosts.scope_by_morph(&scope.kind) else {
            return Ok(None);
        };
        let RefKey::Int(id) = scope.id else {
            return Ok(None);
        };
        Ok(model.exists(id).await?.then_some(scope))
    }

    /// `TagResource::scope`: `{id, type: alias}` through the reference renderer.
    async fn scope(&self, tag: &Tag) -> Result<Option<Value>, TagsError> {
        let Some(scope) = self.live_scope(tag).await? else {
            return Ok(None);
        };
        let reference = ModelRef::new(self.hosts.scope_alias(&scope.kind), scope.id);
        Ok(Some(reference::render_one(SCOPE_ROLE, &reference).await?))
    }

    /// `TagResource` of `tag`, with its ancestors when given.
    pub(crate) async fn tag(&self, tag: &Tag, ancestors: Option<&[Tag]>) -> Result<TagResource, TagsError> {
        let manager = self.manages(tag).await?;
        Ok(TagResource {
            id: tag.id,
            tag_type: tag.tag_type.clone(),
            name: tag.name_text(),
            slug: tag.slug_text(),
            description: tag.description_text(),
            color: tag.color.clone(),
            icon: tag.icon.clone(),
            parent_id: tag.parent_id,
            depth: tag.depth,
            position: tag.position,
            usage_count: manager.then_some(tag.usage_count),
            scope: self.scope(tag).await?,
            ancestors: ancestors.map(|ancestors| ancestors.iter().map(TagSummaryResource::of).collect()),
            translations: (manager && self.translations).then(|| {
                json!({
                    "name": translations(Some(&tag.name)),
                    "description": translations(tag.description.as_ref()),
                    "slug": translations(tag.slug.as_ref()),
                })
            }),
            deleted_at: tag.deleted_at.map(iso8601),
            created_at: tag.created_at.map(iso8601),
            updated_at: tag.updated_at.map(iso8601),
        })
    }

    /// A `TagResource` collection.
    pub(crate) async fn tags(&self, tags: &[Tag]) -> Result<Vec<TagResource>, TagsError> {
        let mut rendered = Vec::with_capacity(tags.len());
        for tag in tags {
            rendered.push(self.tag(tag, None).await?);
        }
        Ok(rendered)
    }
}
