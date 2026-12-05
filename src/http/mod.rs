//! The opt-in JSON API (`TAGS_ROUTES=true`, the PHP twin's `routes/tags.php` and controllers):
//! types, the list (paged, filtered, sorted, or as a tree), show, store, update, delete, restore,
//! move, reorder, suggest and popular, under `TAGS_ROUTES_PREFIX`.
//!
//! Every route sits behind the package's per-minute throttle and, with `TAGS_ROUTES_AUTH`,
//! `Authenticate`: the session guard in the `web` group, or the host's request guard
//! ([`TagsServiceProvider::guard`](crate::TagsServiceProvider::guard)). A package error answers
//! `{message, code}` with its status. Who may read and write is the application's [`TagsGate`].

mod access;
mod index;
mod input;
mod resources;

use laravel::auth::{Authenticate, RequestGuard};
use laravel::container::Registrar;
use laravel::http::middleware::Throttle;
use laravel::http::{Json, Middleware, Next, Request, Response};
use laravel::routing::{Params, Router};
use package_toolkit_for_rust_laravel::reference::{ModelRef, RefKey};
use serde::Serialize;
use serde_json::{Map, Value, json};

pub use access::TagsGate;
pub use resources::{SCOPE_ROLE, TagNodeResource, TagResource, TagSummaryResource, TagTypeResource};

use crate::config::TagsConfig;
use crate::data::{Localized, TagData, TagInput, UpdateTagData};
use crate::enums::TagChildren;
use crate::error::{Message, TagsError};
use crate::handle::{Tags, TypeTags};
use crate::hosts::Hosts;
use crate::keys;
use crate::models::Tag;
use crate::names::MAX_POSITION;
use crate::queries::PopularOn;
use crate::support::{lookup, scope_key};
use crate::types::{TagType, TagTypeRegistry, is_valid_name};
use access::Access;
use input::{Input, Validated};
use resources::Render;

/// Mounts the API's routes on `route` (no prefix, no middleware). The provider mounts them under
/// `TAGS_ROUTES_PREFIX` when `TAGS_ROUTES` is on; with
/// [`without_routes`](crate::TagsServiceProvider::without_routes), mount them yourself:
///
/// ```ignore
/// app.routing().routes(|route| {
///     route.prefix("/admin").middleware(MyAuth).group(tags_for_rust_laravel::http::routes);
/// });
/// ```
pub fn routes(route: &mut Router) {
    route.get("/tag-types", types_index);
    route.get("/tag-types/{type}", types_show);
    route.get("/tags/{type}", tags_index);
    route.post("/tags/{type}", tags_store);
    route
        .get("/tags/{type}/suggest", suggest_tags)
        .middleware(SuggestThrottle);
    route.get("/tags/{type}/popular", popular_tags);
    route.post("/tags/{type}/reorder", reorder_tags);
    route.get("/tags/{type}/{tag}", tags_show);
    route.patch("/tags/{type}/{tag}", tags_update);
    route.delete("/tags/{type}/{tag}", tags_destroy);
    route.post("/tags/{type}/{tag}/move", move_tag);
    route.post("/tags/{type}/{tag}/restore", tags_restore);
}

/// The suggest route's own throttle (`TAGS_ROUTES_SUGGEST_RATE_LIMIT`), read per request so the
/// routes mount before the configuration exists.
#[derive(Debug, Clone, Copy)]
struct SuggestThrottle;

impl Middleware for SuggestThrottle {
    async fn handle(&self, request: Request, next: Next) -> laravel::Result<Response> {
        let limit = u32::try_from(TagsConfig::current().suggest_rate_limit.max(1)).unwrap_or(u32::MAX);
        Throttle::per_minute(limit)
            .bucket("tags-suggest")
            .handle(request, next)
            .await
    }
}

fn prefix_and_rate(config: &TagsConfig) -> (String, u32) {
    (
        format!("/{}", config.routes_prefix().trim_matches('/')),
        u32::try_from(config.rate_limit.max(1)).unwrap_or(u32::MAX),
    )
}

/// Mounts the routes under the configured prefix and throttle: in the `web` group behind the
/// session guard with `TAGS_ROUTES_AUTH`, else without a group or authentication.
pub(crate) fn register(app: &mut Registrar, config: &TagsConfig) {
    let (prefix, rate) = prefix_and_rate(config);
    if config.routes_auth {
        app.routing().web(move |route| {
            route
                .prefix(&prefix)
                .middleware(Authenticate)
                .middleware(Throttle::per_minute(rate).bucket("tags-api"))
                .group(routes);
        });
    } else {
        app.routing().routes(move |route| {
            route
                .prefix(&prefix)
                .middleware(Throttle::per_minute(rate).bucket("tags-api"))
                .group(routes);
        });
    }
}

/// Mounts the routes behind the host's request guard `G` (API tokens, keys), stateless.
pub(crate) fn register_via<G: RequestGuard>(app: &mut Registrar, config: &TagsConfig) {
    if !config.routes_auth {
        register(app, config);
        return;
    }
    let (prefix, rate) = prefix_and_rate(config);
    app.routing().routes(move |route| {
        route
            .prefix(&prefix)
            // Authenticate first (the PHP order `auth`, `throttle:tags-api`): the throttle keys by
            // the user the guard found, and a guest gets its 401 without spending a bucket.
            .middleware(Authenticate::via::<G>())
            .middleware(Throttle::per_minute(rate).bucket("tags-api"))
            .group(routes);
    });
}

/// Why a request failed: a package error (its status, or `404` for a path miss), or anything else
/// the framework renders.
enum Failure {
    Tags(TagsError),
    Path(TagsError),
    Other(laravel::Error),
}

impl From<TagsError> for Failure {
    fn from(error: TagsError) -> Self {
        match error {
            TagsError::Framework(inner) => Self::Other(inner),
            other => Self::Tags(other),
        }
    }
}

impl From<laravel::Error> for Failure {
    fn from(error: laravel::Error) -> Self {
        Self::from(TagsError::lift(error))
    }
}

impl From<laravel::validation::InvalidInput> for Failure {
    fn from(errors: laravel::validation::InvalidInput) -> Self {
        Self::Other(errors.into())
    }
}

type Outcome = Result<Response, Failure>;

fn json(status: u16, body: impl Serialize) -> Response {
    Response::new(Json(body)).with_status(status)
}

fn data(body: impl Serialize) -> Response {
    json(200, json!({ "data": body }))
}

fn error_body(error: &TagsError) -> Value {
    json!({ "message": error.client_message(), "code": error.error_code() })
}

/// The handler's answer: a package error becomes `{message, code}` (the PHP `Controller::error`).
fn respond(outcome: Outcome) -> laravel::Result<Response> {
    match outcome {
        Ok(response) => Ok(response),
        Err(Failure::Tags(error)) => Ok(json(error.status(), error_body(&error))),
        Err(Failure::Path(error)) => Ok(json(404, error_body(&error))),
        Err(Failure::Other(error)) => Err(error),
    }
}

fn forbidden() -> Failure {
    Failure::Other(laravel::abort_with(403, "This action is unauthorized."))
}

/// The query string's flat parameters (`?scope=team:1&tree=1`); the body's values win over them,
/// as PHP's `$request->input()` merges them. Bracketed keys (`filter[…]`, `sort`) belong to the
/// query builder. Each value is trimmed and a blank one is null, as Laravel's `TrimStrings` and
/// `ConvertEmptyStringsToNull` middleware leave them.
fn query_values(request: &Request) -> Map<String, Value> {
    let raw = request.uri().query().unwrap_or_default();
    form_urlencoded::parse(raw.as_bytes())
        .take(MAX_QUERY_VARS)
        .filter(|(key, _)| !key.contains('['))
        .map(|(key, value)| {
            let value = value.trim();
            let value = if value.is_empty() {
                Value::Null
            } else {
                Value::String(value.to_owned())
            };
            (key.into_owned(), value)
        })
        .collect()
}

/// How many query parameters a request may send (PHP's `max_input_vars`).
const MAX_QUERY_VARS: usize = 1000;

/// One API request: its validated input, scope and authorization (the PHP `TagsRequest`).
struct Call<'r> {
    request: &'r Request,
    config: TagsConfig,
    tags: Tags,
    hosts: Hosts,
    access: Access<'r>,
    input: Validated,
    scope: Option<ModelRef>,
}

impl<'r> Call<'r> {
    /// Validates the common and the endpoint's rules, then resolves `?scope=alias:key`.
    async fn new(request: &'r Request, rules: impl FnOnce(&mut Input, &TagsConfig)) -> Result<Self, Failure> {
        let config = TagsConfig::current();
        let mut values = query_values(request);
        let body: Map<String, Value> = request.parse()?;
        values.extend(body);
        let mut input = Input::new(values);
        input.nullable_string("scope", 330);
        input.nullable_boolean("scope_only");
        rules(&mut input, &config);
        let input = input.finish()?;
        let tags = crate::tags().await?;
        let hosts = tags.registry().hosts();
        let access = Access::of(request, config.clone()).await;
        let mut call = Self {
            request,
            config,
            tags,
            hosts,
            access,
            input,
            scope: None,
        };
        call.scope = call.resolve_scope().await?;
        Ok(call)
    }

    /// The PHP `MorphAliases::scope` + `canUseScope`.
    async fn resolve_scope(&self) -> Result<Option<ModelRef>, Failure> {
        let Some(reference) = self.input.text("scope").filter(|reference| !reference.is_empty()) else {
            return Ok(None);
        };
        let (alias, key) = reference.split_once(':').unwrap_or((reference, ""));
        let model = self
            .hosts
            .scope(alias)
            .ok_or_else(|| TagsError::unknown_alias("scope"))?;
        let id = package_toolkit_for_rust_laravel::reference::parse_int_key(key)
            .ok_or_else(|| TagsError::alias_missing("scope"))?;
        if !model.exists(id).await? {
            return Err(TagsError::alias_missing("scope").into());
        }
        let scope = ModelRef::new(model.morph.clone(), RefKey::Int(id));
        if !self.access.can_use_scope(&scope).await {
            return Err(TagsError::alias_missing("scope").into());
        }
        Ok(Some(scope))
    }

    fn include_global(&self) -> bool {
        !self.input.flag("scope_only")
    }

    fn registry(&self) -> &TagTypeRegistry {
        self.tags.registry()
    }

    /// The type a path names, readable by the user (the PHP `Controller::type`).
    async fn tag_type(&self, name: &str) -> Result<std::sync::Arc<TagType>, Failure> {
        let found = if is_valid_name(name) {
            self.registry().find(name)?
        } else {
            None
        };
        let scope = self.scope.as_ref();
        let Some(found) = found else {
            return Err(Failure::Path(TagsError::unknown_type(name)));
        };
        if !self.access.can_see(&found, scope).await {
            return Err(Failure::Path(TagsError::unknown_type(name)));
        }
        if !self.access.can_view(&found, scope).await {
            return Err(forbidden());
        }
        Ok(found)
    }

    async fn authorize_manage(&self, tag_type: &TagType) -> Result<(), Failure> {
        if self.access.can_manage(tag_type, self.scope.as_ref()).await {
            Ok(())
        } else {
            Err(forbidden())
        }
    }

    fn handle(&self, tag_type: &TagType) -> Result<TypeTags, Failure> {
        Ok(self
            .tags
            .tag_type(&tag_type.name)?
            .within(self.scope.as_ref(), self.include_global()))
    }

    fn write_key(&self) -> Result<String, Failure> {
        Ok(scope_key::of(self.scope.as_ref())?)
    }

    /// The tag a path segment names: a key or a slug, in the readable (or, for writes, the
    /// write) scope; a miss is a `404` (the PHP `Controller::pathTag`).
    async fn path_tag(
        &self,
        handle: &TypeTags,
        segment: &str,
        write: bool,
        with_trashed: bool,
    ) -> Result<Tag, Failure> {
        let scope_keys = if write {
            vec![self.write_key()?]
        } else {
            handle.read_scope_keys()?
        };
        let tag_type = handle.definition();
        let found = if keys::is_tag_key(segment) {
            match keys::parse(segment) {
                Some(id) => {
                    Tag::query()
                        .filter(Tag::tag_type.eq(tag_type.name.clone()))
                        .filter(laravel::db::col("tags.scope_key").is_in(scope_keys))
                        .filter(Tag::id.eq(id))
                        .filter((!with_trashed).then(Tag::live))
                        .first()
                        .await?
                }
                None => None,
            }
        } else {
            let mut found = lookup::by_strings(tag_type, &scope_keys, &[segment.to_owned()], false).await?;
            match found.pop() {
                Some((_, tag)) => Some(tag),
                None if with_trashed => handle.find_trashed(segment).await?,
                None => None,
            }
        };
        found.ok_or_else(|| Failure::Path(TagsError::not_found_generic()))
    }

    /// The tag a body field names by key, in the write scope (the PHP `Controller::bodyTag`).
    async fn body_tag(&self, tag_type: &TagType, key: Option<&Value>) -> Result<Option<Tag>, Failure> {
        let key = match key {
            None | Some(Value::Null) => return Ok(None),
            Some(Value::String(text)) if text.is_empty() => return Ok(None),
            Some(Value::String(text)) => text.clone(),
            Some(Value::Number(number)) => number.to_string(),
            Some(_) => return Err(TagsError::not_found_generic().into()),
        };
        let Some(id) = keys::parse(&key) else {
            return Err(TagsError::not_found_generic().into());
        };
        let found = Tag::query()
            .filter(Tag::live())
            .filter(Tag::tag_type.eq(tag_type.name.clone()))
            .filter(Tag::scope_key.eq(self.write_key()?))
            .filter(Tag::id.eq(id))
            .first()
            .await?;
        found.map(Some).ok_or_else(|| TagsError::not_found_generic().into())
    }

    fn render(&self, translations: bool) -> Render<'_, 'r> {
        Render {
            access: &self.access,
            registry: self.tags.registry(),
            hosts: &self.hosts,
            request_scope: self.scope.as_ref(),
            translations,
        }
    }
}

/// A request map of strings, as the PHP `TagController::map` keeps them.
fn localized(value: Option<&Value>) -> Localized {
    let pairs = match value {
        Some(Value::Object(map)) => map
            .iter()
            .filter_map(|(locale, text)| match text {
                Value::String(text) if !text.is_empty() => Some((locale.clone(), Some(text.clone()))),
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    };
    Localized::Map(pairs)
}

/// Description changes: each locale set, or cleared by a blank (the PHP `descriptionChanges`).
fn description_changes(value: Option<&Value>) -> Localized {
    let pairs = match value {
        Some(Value::Object(map)) => map
            .iter()
            .map(|(locale, text)| match text {
                Value::String(text) if !text.is_empty() => (locale.clone(), Some(text.clone())),
                _ => (locale.clone(), None),
            })
            .collect(),
        _ => Vec::new(),
    };
    Localized::Map(pairs)
}

fn non_empty(map: Localized) -> Option<Localized> {
    (!map.is_empty_map()).then_some(map)
}

fn string(value: Option<&Value>) -> Option<String> {
    value.and_then(Value::as_str).map(str::to_owned)
}

/// `GET tag-types`.
async fn types_index(request: Request) -> laravel::Result<Response> {
    respond(types_index_call(&request).await)
}

async fn types_index_call(request: &Request) -> Outcome {
    let call = Call::new(request, |_, _| {}).await?;
    let mut visible = Vec::new();
    for tag_type in call.tags.types()? {
        let scope = call.scope.as_ref();
        if call.access.can_see(&tag_type, scope).await && call.access.can_view(&tag_type, scope).await {
            visible.push(TagTypeResource::of(&tag_type));
        }
    }
    Ok(data(visible))
}

/// `GET tag-types/{type}`.
async fn types_show(Params(name): Params<String>, request: Request) -> laravel::Result<Response> {
    respond(types_show_call(&request, &name).await)
}

async fn types_show_call(request: &Request, name: &str) -> Outcome {
    let call = Call::new(request, |_, _| {}).await?;
    let tag_type = call.tag_type(name).await?;
    Ok(data(TagTypeResource::of(&tag_type)))
}

/// `GET tags/{type}`.
async fn tags_index(Params(name): Params<String>, request: Request) -> laravel::Result<Response> {
    respond(tags_index_call(&request, &name).await)
}

async fn tags_index_call(request: &Request, name: &str) -> Outcome {
    let call = Call::new(request, |input, config| {
        input.nullable_array("filter");
        input.nullable_string("sort", 100);
        input.nullable_integer("page", 1, i64::MAX);
        input.nullable_integer("per_page", 1, config.max_per_page);
        input.nullable_boolean("tree");
        input.nullable_in("include", &["translations"]);
    })
    .await?;
    let tag_type = call.tag_type(name).await?;
    let manager = call.access.can_manage(&tag_type, call.scope.as_ref()).await;
    let handle = call.handle(&tag_type)?;
    let translations = manager && call.input.text("include") == Some("translations");
    if call.input.flag("tree") && tag_type.hierarchical {
        let max = call.config.max_tree_nodes;
        if i64::try_from(handle.query()?.count().await?).unwrap_or(i64::MAX) > max {
            let message = Message::with("messages.api.tree_too_large", &[("max", &max.to_string())]).text();
            return Ok(json(422, json!({ "message": message, "code": "tree_too_large" })));
        }
        let tree: Vec<TagNodeResource> = handle.tree(None).await?.iter().map(TagNodeResource::of).collect();
        return Ok(data(tree));
    }
    let mut manageable = Vec::new();
    for key in handle.read_scope_keys()? {
        let scope = if key == scope_key::GLOBAL {
            None
        } else {
            call.scope.as_ref()
        };
        if call.access.can_manage(&tag_type, scope).await {
            manageable.push(key);
        }
    }
    let per_page = call
        .input
        .int("per_page")
        .unwrap_or_else(|| call.config.max_per_page.min(20));
    let page = index::query(&tag_type.name, handle.read_scope_keys()?, call.request, &manageable)?
        .paginate(u64::try_from(per_page).unwrap_or(20))
        .await?
        .with_query_string();
    let rendered = call.render(translations).tags(page.items()).await?;
    let mut rendered = rendered.into_iter();
    let page = serde_json::to_value(page.map(|_| rendered.next())).map_err(laravel::Error::from)?;
    Ok(json(200, paged(&page)))
}

/// A paginator as Laravel's resource collection wraps it: `{data, links, meta}`.
fn paged(page: &Value) -> Value {
    let field = |name: &str| page.get(name).cloned().unwrap_or(Value::Null);
    json!({
        "data": field("data"),
        "links": {
            "first": field("first_page_url"),
            "last": field("last_page_url"),
            "prev": field("prev_page_url"),
            "next": field("next_page_url"),
        },
        "meta": {
            "current_page": field("current_page"),
            "from": field("from"),
            "last_page": field("last_page"),
            "links": field("links"),
            "path": field("path"),
            "per_page": field("per_page"),
            "to": field("to"),
            "total": field("total"),
        },
    })
}

/// `GET tags/{type}/{tag}`.
async fn tags_show(Params((name, tag)): Params<(String, String)>, request: Request) -> laravel::Result<Response> {
    respond(tags_show_call(&request, &name, &tag).await)
}

async fn tags_show_call(request: &Request, name: &str, segment: &str) -> Outcome {
    let call = Call::new(request, |_, _| {}).await?;
    let tag_type = call.tag_type(name).await?;
    let handle = call.handle(&tag_type)?;
    let tag = call.path_tag(&handle, segment, false, false).await?;
    let ancestors = call.tags.load_ancestors(std::slice::from_ref(&tag)).await?;
    let ancestors = ancestors.into_iter().next().unwrap_or_default();
    Ok(data(call.render(false).tag(&tag, Some(&ancestors)).await?))
}

/// `POST tags/{type}`.
async fn tags_store(Params(name): Params<String>, request: Request) -> laravel::Result<Response> {
    respond(tags_store_call(&request, &name).await)
}

async fn tags_store_call(request: &Request, name: &str) -> Outcome {
    let call = Call::new(request, |input, config| {
        input.stringify("parent");
        input.translations("name", true, false, config.name_max());
        input.translations("description", false, false, config.description_max());
        input.translations("slug", false, false, config.slug_max());
        input.nullable_string("color", 7);
        input.nullable_string("icon", 64);
        input.nullable_string("parent", 64);
        input.nullable_integer("position", 0, MAX_POSITION);
    })
    .await?;
    let tag_type = call.tag_type(name).await?;
    call.authorize_manage(&tag_type).await?;
    let mut data_in = TagData::new(localized(call.input.get("name")));
    data_in.description = non_empty(localized(call.input.get("description")));
    data_in.slug = non_empty(localized(call.input.get("slug")));
    data_in.color = string(call.input.get("color"));
    data_in.icon = string(call.input.get("icon"));
    if call.input.has("parent") {
        data_in.parent = Some(call.body_tag(&tag_type, call.input.get("parent")).await?);
    }
    data_in.position = call.input.int("position");
    let tag = call.handle(&tag_type)?.create(data_in).await?;
    Ok(json(201, json!({ "data": call.render(false).tag(&tag, None).await? })))
}

/// `PATCH tags/{type}/{tag}`.
async fn tags_update(Params((name, tag)): Params<(String, String)>, request: Request) -> laravel::Result<Response> {
    respond(tags_update_call(&request, &name, &tag).await)
}

async fn tags_update_call(request: &Request, name: &str, segment: &str) -> Outcome {
    let call = Call::new(request, |input, config| {
        input.translations("name", false, false, config.name_max());
        input.translations("description", false, true, config.description_max());
        input.translations("slug", false, false, config.slug_max());
        input.nullable_string("color", 7);
        input.nullable_string("icon", 64);
    })
    .await?;
    let tag_type = call.tag_type(name).await?;
    call.authorize_manage(&tag_type).await?;
    let handle = call.handle(&tag_type)?;
    let tag = call.path_tag(&handle, segment, true, false).await?;
    let mut changes = UpdateTagData::new();
    if call.input.has("name") {
        changes.name = Some(localized(call.input.get("name")));
    }
    if call.input.has("description") {
        changes.description = Some(match call.input.get("description") {
            Some(Value::Null) => None,
            other => Some(description_changes(other)),
        });
    }
    if call.input.has("slug") {
        changes.slug = Some(localized(call.input.get("slug")));
    }
    if call.input.has("color") {
        changes.color = Some(string(call.input.get("color")));
    }
    if call.input.has("icon") {
        changes.icon = Some(string(call.input.get("icon")));
    }
    let updated = handle.update(&tag, changes).await?;
    Ok(data(call.render(false).tag(&updated, None).await?))
}

/// `DELETE tags/{type}/{tag}`.
async fn tags_destroy(Params((name, tag)): Params<(String, String)>, request: Request) -> laravel::Result<Response> {
    respond(tags_destroy_call(&request, &name, &tag).await)
}

async fn tags_destroy_call(request: &Request, name: &str, segment: &str) -> Outcome {
    let values: Vec<&str> = TagChildren::ALL.iter().map(|case| case.as_str()).collect();
    let call = Call::new(request, |input, _| input.nullable_in("children", &values)).await?;
    let tag_type = call.tag_type(name).await?;
    call.authorize_manage(&tag_type).await?;
    let handle = call.handle(&tag_type)?;
    let children = call
        .input
        .text("children")
        .and_then(TagChildren::from_value)
        .unwrap_or(TagChildren::Refuse);
    let tag = call.path_tag(&handle, segment, true, false).await?;
    let deleted = handle.delete(&tag, children).await?;
    Ok(data(call.render(false).tag(&deleted, None).await?))
}

/// `POST tags/{type}/{tag}/restore`.
async fn tags_restore(Params((name, tag)): Params<(String, String)>, request: Request) -> laravel::Result<Response> {
    respond(tags_restore_call(&request, &name, &tag).await)
}

async fn tags_restore_call(request: &Request, name: &str, segment: &str) -> Outcome {
    let call = Call::new(request, |_, _| {}).await?;
    let tag_type = call.tag_type(name).await?;
    call.authorize_manage(&tag_type).await?;
    let handle = call.handle(&tag_type)?;
    let tag = call.path_tag(&handle, segment, true, true).await?;
    let restored = handle.restore(&tag).await?;
    Ok(data(call.render(false).tag(&restored, None).await?))
}

/// `POST tags/{type}/{tag}/move`.
async fn move_tag(Params((name, tag)): Params<(String, String)>, request: Request) -> laravel::Result<Response> {
    respond(move_tag_call(&request, &name, &tag).await)
}

async fn move_tag_call(request: &Request, name: &str, segment: &str) -> Outcome {
    let call = Call::new(request, |input, _| {
        input.stringify("parent");
        if input.present("parent") {
            input.nullable_string("parent", 64);
        }
        input.nullable_integer("position", 0, MAX_POSITION);
    })
    .await?;
    let tag_type = call.tag_type(name).await?;
    call.authorize_manage(&tag_type).await?;
    let handle = call.handle(&tag_type)?;
    let tag = call.path_tag(&handle, segment, true, false).await?;
    let parent = call.body_tag(&tag_type, call.input.get("parent")).await?;
    let moved = handle
        .move_to(&tag, parent.as_ref(), call.input.int("position"))
        .await?;
    Ok(data(call.render(false).tag(&moved, None).await?))
}

/// `POST tags/{type}/reorder`.
async fn reorder_tags(Params(name): Params<String>, request: Request) -> laravel::Result<Response> {
    respond(reorder_tags_call(&request, &name).await)
}

async fn reorder_tags_call(request: &Request, name: &str) -> Outcome {
    let call = Call::new(request, |input, _| {
        input.stringify("parent");
        input.stringify_list("order");
        input.nullable_string("parent", 64);
        input.string_list("order", 1000, 64);
    })
    .await?;
    let tag_type = call.tag_type(name).await?;
    call.authorize_manage(&tag_type).await?;
    let order: Vec<TagInput> = match call.input.get("order") {
        Some(Value::Array(items)) => items
            .iter()
            .filter_map(Value::as_str)
            .map(|key| TagInput::Name(key.to_owned()))
            .collect(),
        _ => Vec::new(),
    };
    let parent = call.body_tag(&tag_type, call.input.get("parent")).await?;
    let reordered = call.handle(&tag_type)?.reorder(parent.as_ref(), order).await?;
    Ok(data(call.render(false).tags(&reordered).await?))
}

/// `GET tags/{type}/suggest`.
async fn suggest_tags(Params(name): Params<String>, request: Request) -> laravel::Result<Response> {
    respond(suggest_tags_call(&request, &name).await)
}

async fn suggest_tags_call(request: &Request, name: &str) -> Outcome {
    let call = Call::new(request, |input, config| {
        input.required_string("q", 1, 64);
        input.nullable_integer("limit", 1, config.suggest_max_limit);
    })
    .await?;
    let tag_type = call.tag_type(name).await?;
    let term = call.input.text("q").unwrap_or_default().to_owned();
    let tags = call.handle(&tag_type)?.suggest(&term, call.input.int("limit")).await?;
    Ok(data(call.render(false).tags(&tags).await?))
}

/// `GET tags/{type}/popular`.
async fn popular_tags(Params(name): Params<String>, request: Request) -> laravel::Result<Response> {
    respond(popular_tags_call(&request, &name).await)
}

async fn popular_tags_call(request: &Request, name: &str) -> Outcome {
    let call = Call::new(request, |input, config| {
        input.nullable_integer("limit", 1, config.popular_max_limit);
        input.nullable_string("on", 64);
    })
    .await?;
    let tag_type = call.tag_type(name).await?;
    let on = match call.input.text("on").filter(|alias| !alias.is_empty()) {
        Some(alias) => {
            let model = call
                .hosts
                .taggable(alias)
                .ok_or_else(|| TagsError::unknown_alias("taggable"))?;
            Some(PopularOn {
                morph: model.morph.clone(),
                table: model.table.clone(),
                key: model.key.clone(),
                // PHP counts through the class's own query, so its global scopes apply: here the
                // soft deletes (a host's other scopes can't, see the docs).
                condition: Some(model.visible()),
                soft_deletes: model.soft_deletes,
            })
        }
        None => None,
    };
    let tags = call
        .handle(&tag_type)?
        .popular(call.input.int("limit"), on.as_ref())
        .await?;
    Ok(data(call.render(false).tags(&tags).await?))
}
