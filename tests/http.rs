//! The JSON API's guards: authentication, abilities, scopes, private types, throttles and
//! resources without class names.

// Its host fixtures are integer-keyed: the `uuid-keys` / `ulid-keys` builds run `string_keys.rs`.
#![cfg(not(any(feature = "uuid-keys", feature = "ulid-keys")))]

mod common;

use std::sync::{Arc, Mutex, PoisonError};

use laravel::http::Request;
use laravel::testing::prelude::*;
use package_toolkit_for_rust_laravel::async_trait;
use package_toolkit_for_rust_laravel::reference::{ModelRef, RenderReference};
use serde_json::{Value, json};
use tags_for_rust_laravel::{TagType, TagsGate, tags};

type Manage = dyn Fn(&common::User, &TagType, Option<&ModelRef>) -> bool + Send + Sync;
type Scope = dyn Fn(&ModelRef) -> bool + Send + Sync;

/// A gate answering with closures, recording each manage call as `type:scope`.
struct Gate {
    manage: Box<Manage>,
    scope: Box<Scope>,
    view: Option<String>,
    calls: Mutex<Vec<String>>,
}

#[async_trait]
impl TagsGate for Gate {
    async fn allows(&self, ability: &str, request: &Request, tag_type: &TagType, scope: Option<&ModelRef>) -> bool {
        let Ok(Some(user)) = request.user::<common::User>().await else {
            return false;
        };
        if Some(ability) == self.view.as_deref() {
            return tag_type.name == "label";
        }
        self.calls.lock().unwrap_or_else(PoisonError::into_inner).push(format!(
            "{}:{}",
            tag_type.name,
            scope.map_or_else(|| "global".to_owned(), |scope| scope.id.to_string())
        ));
        (self.manage)(&user, tag_type, scope)
    }

    async fn allows_scope(&self, _ability: &str, _request: &Request, scope: &ModelRef) -> bool {
        (self.scope)(scope)
    }
}

fn gate(
    app: &Application,
    manage: impl Fn(&common::User, &TagType, Option<&ModelRef>) -> bool + Send + Sync + 'static,
    scope: impl Fn(&ModelRef) -> bool + Send + Sync + 'static,
) -> Arc<Gate> {
    let gate = Arc::new(Gate {
        manage: Box::new(manage),
        scope: Box::new(scope),
        view: None,
        calls: Mutex::new(Vec::new()),
    });
    app.swap_as(gate.clone() as Arc<dyn TagsGate>);
    gate
}

struct World {
    acme: common::Team,
    globex: common::Team,
    theirs: tags_for_rust_laravel::Tag,
}

/// Labels: a global "Printer", Acme's "Ours" and Globex's "Fax".
async fn world() -> laravel::Result<World> {
    let tags = tags().await?;
    tags.define("label", |rules| rules)?;
    let label = tags.tag_type("label")?;
    let acme = common::team("Acme").await?;
    let globex = common::team("Globex").await?;
    label.make("Printer").create().await?;
    label
        .within(Some(&common::team_ref(&acme)), true)
        .make("Ours")
        .create()
        .await?;
    let theirs = label
        .within(Some(&common::team_ref(&globex)), true)
        .make("Fax")
        .create()
        .await?;
    Ok(World { acme, globex, theirs })
}

async fn json_call(app: &Application, user: &common::User, method: &str, uri: &str, body: Value) -> (u16, Value) {
    let request = match method {
        "GET" => app.get(uri),
        "POST" => app.post(uri),
        "PATCH" => app.patch(uri),
        _ => app.delete(uri),
    }
    .header("accept", "application/json");
    let request = if method == "GET" { request } else { request.json(body) };
    let response = request.acting_as(user).await;
    let status = response.status().as_u16();
    (status, serde_json::from_str(&response.text()).unwrap_or(Value::Null))
}

async fn get(app: &Application, user: &common::User, uri: &str) -> (u16, Value) {
    json_call(app, user, "GET", uri, Value::Null).await
}

#[laravel::test(app = common::create)]
async fn the_scope_parameter_takes_aliases_only(app: Application) -> laravel::Result<()> {
    common::gates(&app);
    let world = world().await?;
    let user = common::user(false).await?;
    let acme = world.acme.id;
    let (status, body) = get(&app, &user, &format!("/api/tags/label?scope=team:{acme}")).await;
    assert_eq!((status, body["data"].as_array().map(Vec::len)), (200, Some(2)));
    let (_, body) = get(&app, &user, &format!("/api/tags/label?scope=team:{acme}&scope_only=1")).await;
    assert_eq!(body["data"].as_array().map(Vec::len), Some(1));
    for reference in [
        "Team:1",
        "user:1",
        "team",
        "team:abc",
        "team:",
        "team:1.5",
        "team:999999",
        "team:1'%20or%201=1",
        "team:9223372036854775808",
        "team:99999999999999999999999999",
    ] {
        let (status, body) = get(&app, &user, &format!("/api/tags/label?scope={reference}")).await;
        assert_eq!(
            (status, body["code"].as_str()),
            (422, Some("unknown_alias")),
            "{reference}"
        );
    }
    Ok(())
}

#[laravel::test(app = common::create)]
async fn oversized_keys_never_500(app: Application) -> laravel::Result<()> {
    common::gates(&app);
    world().await?;
    tags().await?.define("genre", |rules| rules.hierarchical(None))?;
    let root = tags().await?.tag_type("genre")?.make("Root").create().await?;
    let admin = common::user(true).await?;
    let huge = "9999999999999999999";
    assert_eq!(get(&app, &admin, &format!("/api/tags/label/{huge}")).await.0, 404);
    for uri in [
        format!("/api/tags/label?filter[parent]={huge}"),
        format!("/api/tags/label?filter[ids]={huge}"),
    ] {
        let (status, body) = get(&app, &admin, &uri).await;
        assert_eq!((status, body["data"].as_array().map(Vec::len)), (200, Some(0)), "{uri}");
    }
    let posts = [
        (
            "/api/tags/genre".to_owned(),
            json!({"name": {"en": "Child"}, "parent": huge}),
        ),
        (format!("/api/tags/genre/{}/move", root.id), json!({"parent": huge})),
        (
            "/api/tags/genre/reorder".to_owned(),
            json!({"parent": huge, "order": []}),
        ),
    ];
    for (uri, body) in posts {
        let (status, body) = json_call(&app, &admin, "POST", &uri, body).await;
        assert_eq!((status, body["code"].as_str()), (422, Some("tag_not_found")), "{uri}");
    }
    assert!(tags().await?.find(huge).await?.is_none());
    Ok(())
}

#[laravel::test(app = common::create)]
async fn a_forbidden_scope_answers_like_a_missing_one(app: Application) -> laravel::Result<()> {
    let world = world().await?;
    let acme = world.acme.id;
    gate(
        &app,
        |_, _, _| true,
        move |scope| scope.id.to_string() == acme.to_string(),
    );
    let user = common::user(false).await?;
    assert_eq!(
        get(&app, &user, &format!("/api/tags/label?scope=team:{acme}")).await.0,
        200
    );
    let forbidden = get(&app, &user, &format!("/api/tags/label?scope=team:{}", world.globex.id)).await;
    let missing = get(&app, &user, "/api/tags/label?scope=team:999999").await;
    assert_eq!(forbidden.0, 422);
    assert_eq!(forbidden, missing);
    // Canonical keys only: `0<id>` and `+<id>` never name the team.
    for spelling in [format!("0{acme}"), format!("%2B{acme}")] {
        let padded = get(&app, &user, &format!("/api/tags/label?scope=team:{spelling}")).await;
        assert_eq!(padded, missing, "{spelling}");
    }
    Ok(())
}

#[laravel::test(app = common::create)]
async fn foreign_scope_tags_answer_like_missing_ones(app: Application) -> laravel::Result<()> {
    common::gates(&app);
    let world = world().await?;
    let admin = common::user(true).await?;
    let acme = format!("scope=team:{}", world.acme.id);
    let missing = get(&app, &admin, &format!("/api/tags/label/nope?{acme}")).await;
    assert_eq!(missing.0, 404);
    assert_eq!(
        get(&app, &admin, &format!("/api/tags/label/{}?{acme}", world.theirs.id)).await,
        missing
    );
    assert_eq!(get(&app, &admin, &format!("/api/tags/label/fax?{acme}")).await, missing);
    let (status, body) = json_call(
        &app,
        &admin,
        "POST",
        &format!("/api/tags/label/reorder?{acme}"),
        json!({"order": [world.theirs.id.to_string()]}),
    )
    .await;
    assert_eq!(
        (status, body),
        (
            422,
            json!({"message": "The tag does not exist.", "code": "tag_not_found"})
        )
    );
    // Readable through the scope, never writable through it.
    assert_eq!(
        get(&app, &admin, &format!("/api/tags/label/printer?{acme}")).await.0,
        200
    );
    let patch = json_call(
        &app,
        &admin,
        "PATCH",
        &format!("/api/tags/label/printer?{acme}"),
        json!({"name": {"en": "Copier"}}),
    )
    .await;
    assert_eq!(patch.0, 404);
    assert_eq!(
        json_call(
            &app,
            &admin,
            "DELETE",
            &format!("/api/tags/label/printer?{acme}"),
            json!({})
        )
        .await
        .0,
        404
    );
    Ok(())
}

#[laravel::test(app = common::create)]
async fn managing_needs_the_ability_per_type_and_scope(app: Application) -> laravel::Result<()> {
    let world = world().await?;
    tags().await?.define("genre", |rules| rules.hierarchical(None))?;
    let gate = gate(
        &app,
        |_, tag_type, scope| tag_type.name == "label" && scope.is_some(),
        |_| true,
    );
    let user = common::user(false).await?;
    let acme = world.acme.id;
    let created = json_call(
        &app,
        &user,
        "POST",
        &format!("/api/tags/label?scope=team:{acme}"),
        json!({"name": {"en": "Mine"}}),
    )
    .await;
    assert_eq!(created.0, 201);
    assert_eq!(created.1["data"]["scope"], json!({"id": acme, "type": "team"}));
    assert_eq!(
        json_call(
            &app,
            &user,
            "POST",
            "/api/tags/label",
            json!({"name": {"en": "Everyone"}})
        )
        .await
        .0,
        403
    );
    assert_eq!(
        json_call(&app, &user, "POST", "/api/tags/genre", json!({"name": {"en": "Jazz"}}))
            .await
            .0,
        403
    );
    let calls = gate.calls.lock().unwrap_or_else(PoisonError::into_inner).clone();
    assert!(
        calls.contains(&format!("label:{acme}")) && calls.contains(&"label:global".to_owned()),
        "{calls:?}"
    );
    Ok(())
}

#[laravel::test(app = common::create)]
async fn without_a_gate_writes_and_scopes_are_denied(app: Application) -> laravel::Result<()> {
    let world = world().await?;
    let admin = common::user(true).await?;
    assert_eq!(
        json_call(&app, &admin, "POST", "/api/tags/label", json!({"name": {"en": "Live"}}))
            .await
            .0,
        403
    );
    let (status, body) = get(&app, &admin, &format!("/api/tags/label?scope=team:{}", world.acme.id)).await;
    assert_eq!((status, body["code"].as_str()), (422, Some("unknown_alias")));
    let (status, body) = get(&app, &admin, "/api/tags/label").await;
    assert_eq!(status, 200);
    assert!(body["data"][0].get("usage_count").is_none(), "{body}");
    assert_eq!(
        get(&app, &admin, "/api/tags/label?include=translations").await.1["data"][0].get("translations"),
        None
    );
    Ok(())
}

fn with_view_ability() -> Application {
    common::create_with(&[("TAGS_ABILITY_VIEW", "tags.view")])
}

#[laravel::test(app = with_view_ability)]
async fn a_view_ability_guards_reads(app: Application) -> laravel::Result<()> {
    world().await?;
    tags().await?.define("genre", |rules| rules.hierarchical(None))?;
    let gate = Arc::new(Gate {
        manage: Box::new(|_, _, _| false),
        scope: Box::new(|_| true),
        view: Some("tags.view".to_owned()),
        calls: Mutex::new(Vec::new()),
    });
    app.swap_as(gate as Arc<dyn TagsGate>);
    let user = common::user(false).await?;
    assert_eq!(get(&app, &user, "/api/tags/label").await.0, 200);
    assert_eq!(get(&app, &user, "/api/tags/genre").await.0, 403);
    let (_, body) = get(&app, &user, "/api/tag-types").await;
    let names: Vec<&str> = body["data"]
        .as_array()
        .map_or_default(|types| types.iter().filter_map(|row| row["name"].as_str()).collect());
    assert_eq!(names, ["label"]);
    Ok(())
}

#[laravel::test(app = common::create)]
async fn private_types_are_visible_to_their_managers_only(app: Application) -> laravel::Result<()> {
    let tags = tags().await?;
    tags.define("internal", |rules| rules.private(true))?;
    tags.tag_type("internal")?.make("Secret").create().await?;
    gate(
        &app,
        |user, tag_type, _| user.is_admin && tag_type.name == "internal",
        |_| true,
    );
    let reader = common::user(false).await?;
    let (_, body) = get(&app, &reader, "/api/tag-types").await;
    assert!(!body.to_string().contains("internal"), "{body}");
    for uri in [
        "/api/tag-types/internal",
        "/api/tags/internal",
        "/api/tags/internal/secret",
        "/api/tags/internal/suggest?q=s",
        "/api/tags/internal/popular",
    ] {
        let (status, body) = get(&app, &reader, uri).await;
        assert_eq!(
            (status, body["code"].as_str()),
            (404, Some("unknown_tag_type")),
            "{uri}"
        );
    }
    let admin = common::user(true).await?;
    assert!(
        get(&app, &admin, "/api/tag-types")
            .await
            .1
            .to_string()
            .contains("internal")
    );
    let (status, body) = get(&app, &admin, "/api/tags/internal").await;
    assert_eq!((status, body["data"][0]["usage_count"].as_i64()), (200, Some(0)));
    assert_eq!(
        json_call(
            &app,
            &admin,
            "POST",
            "/api/tags/internal",
            json!({"name": {"en": "Also"}})
        )
        .await
        .0,
        201
    );
    Ok(())
}

#[laravel::test(app = common::create)]
async fn bodies_are_validated(app: Application) -> laravel::Result<()> {
    common::gates(&app);
    world().await?;
    let admin = common::user(true).await?;
    let cases = [
        json!({}),
        json!({"name": "plain"}),
        json!({"name": {"en": "Ok"}, "position": -1}),
        json!({"name": {"en": "Ok"}, "color": 5}),
        json!({"name": {"xx": "Ok"}}),
    ];
    for body in cases {
        let (status, response) = json_call(&app, &admin, "POST", "/api/tags/label", body.clone()).await;
        assert_eq!(status, 422, "{body} {response}");
        assert!(response.get("message").is_some(), "{response}");
    }
    let (status, response) = get(&app, &admin, "/api/tags/label?per_page=abc&tree=maybe").await;
    assert_eq!(status, 422, "{response}");
    assert!(response["errors"].get("per_page").is_some(), "{response}");
    Ok(())
}

#[laravel::test(app = common::create)]
async fn guests_get_401(app: Application) -> laravel::Result<()> {
    let _ = &app;
    app.get("/api/tag-types")
        .header("accept", "application/json")
        .await
        .assert_status(401);
    Ok(())
}

fn throttled() -> Application {
    common::create_with(&[("TAGS_ROUTES_SUGGEST_RATE_LIMIT", "2")])
}

#[laravel::test(app = throttled)]
async fn suggest_is_throttled(app: Application) -> laravel::Result<()> {
    common::gates(&app);
    world().await?;
    let user = common::user(false).await?;
    for _ in 0..2 {
        assert_eq!(get(&app, &user, "/api/tags/label/suggest?q=pri").await.0, 200);
    }
    assert_eq!(get(&app, &user, "/api/tags/label/suggest?q=pri").await.0, 429);
    assert_eq!(get(&app, &user, "/api/tags/label").await.0, 200);
    Ok(())
}

fn routes_off() -> Application {
    common::create_with(&[("TAGS_ROUTES", "false")])
}

#[laravel::test(app = routes_off)]
async fn the_api_is_off_unless_switched_on(app: Application) -> laravel::Result<()> {
    let user = common::user(false).await?;
    assert_eq!(get(&app, &user, "/api/tag-types").await.0, 404);
    Ok(())
}

fn host_routes() -> Application {
    common::configure_with(common::provider().without_routes(), &[])
        .with_routing(|routing, _| {
            routing.routes(|route| {
                route.prefix("/admin").group(tags_for_rust_laravel::http::routes);
            });
        })
        .create()
}

#[laravel::test(app = host_routes)]
async fn a_host_mounts_the_routes_itself(app: Application) -> laravel::Result<()> {
    let user = common::user(false).await?;
    assert_eq!(get(&app, &user, "/api/tag-types").await.0, 404);
    assert_eq!(get(&app, &user, "/admin/tag-types").await.0, 200);
    Ok(())
}

struct Cards;

#[async_trait]
impl RenderReference for Cards {
    async fn render(&self, role: &str, references: &[ModelRef]) -> laravel::Result<Vec<Value>> {
        Ok(references
            .iter()
            .map(|reference| json!({ "id": reference.id, "role": role, "name": "Acme Inc." }))
            .collect())
    }
}

#[laravel::test(app = common::create)]
async fn resources_carry_no_class_names_and_the_scope_renderer_swaps(app: Application) -> laravel::Result<()> {
    common::gates(&app);
    let world = world().await?;
    let admin = common::user(true).await?;
    let uri = format!("/api/tags/label?scope=team:{}&include=translations", world.acme.id);
    let (_, body) = get(&app, &admin, &uri).await;
    testing_for_rust_laravel::json::assert_no_class_names(&body);
    let scoped = body["data"]
        .as_array()
        .and_then(|rows| rows.iter().find(|row| row["scope"].is_object()).cloned());
    assert_eq!(
        scoped.map(|row| row["scope"].clone()),
        Some(json!({"id": world.acme.id, "type": "team"}))
    );
    app.swap_as(Arc::new(Cards) as Arc<dyn RenderReference>);
    let (_, body) = get(&app, &admin, &uri).await;
    let scoped = body["data"]
        .as_array()
        .and_then(|rows| rows.iter().find(|row| row["scope"].is_object()).cloned());
    assert_eq!(
        scoped.map(|row| row["scope"].clone()),
        Some(json!({"id": world.acme.id, "role": "tags.scope", "name": "Acme Inc."}))
    );
    Ok(())
}

/// A stateless guard: the `x-user` header names the user.
struct HeaderKeys;

impl laravel::auth::RequestGuard for HeaderKeys {
    type User = common::User;

    async fn user(&self, request: &mut Request) -> laravel::Result<Option<common::User>> {
        let Some(id) = request.header("x-user").and_then(|id| id.parse::<i64>().ok()) else {
            return Ok(None);
        };
        common::User::query().filter(common::User::id.eq(id)).first().await
    }
}

fn with_request_guard() -> Application {
    common::configure_with(common::provider().guard::<HeaderKeys>(), &[]).create()
}

#[laravel::test(app = with_request_guard)]
async fn a_request_guard_protects_the_api(app: Application) -> laravel::Result<()> {
    app.swap_as(Arc::new(HeaderKeys));
    common::gates(&app);
    world().await?;
    let admin = common::user(true).await?;
    app.get("/api/tag-types")
        .header("accept", "application/json")
        .await
        .assert_status(401);
    app.get("/api/tag-types")
        .header("accept", "application/json")
        .header("x-user", admin.id.to_string())
        .await
        .assert_status(200);
    app.post("/api/tags/label")
        .header("accept", "application/json")
        .header("x-user", admin.id.to_string())
        .json(json!({"name": {"en": "Keyed"}}))
        .await
        .assert_status(201);
    Ok(())
}

fn with_request_guard_throttled() -> Application {
    common::configure_with(
        common::provider().guard::<HeaderKeys>(),
        &[("TAGS_ROUTES_RATE_LIMIT", "2")],
    )
    .create()
}

#[laravel::test(app = with_request_guard_throttled)]
async fn a_request_guard_throttles_per_user_after_authenticating(app: Application) -> laravel::Result<()> {
    app.swap_as(Arc::new(HeaderKeys));
    common::gates(&app);
    world().await?;
    let first = common::user(true).await?;
    let second = common::user(true).await?;
    // Guests are refused before they can spend anyone's budget.
    for _ in 0..3 {
        app.get("/api/tag-types")
            .header("accept", "application/json")
            .await
            .assert_status(401);
    }
    // One bucket per user, not one per address.
    for user in [&first, &second] {
        for _ in 0..2 {
            app.get("/api/tag-types")
                .header("accept", "application/json")
                .header("x-user", user.id.to_string())
                .await
                .assert_status(200);
        }
    }
    app.get("/api/tag-types")
        .header("accept", "application/json")
        .header("x-user", first.id.to_string())
        .await
        .assert_status(429);
    Ok(())
}

#[laravel::test(app = common::create)]
async fn a_trashed_scope_owner_is_unknown_to_the_api(app: Application) -> laravel::Result<()> {
    common::gates(&app);
    let world = world().await?;
    let admin = common::user(true).await?;
    let acme = world.acme.id;
    laravel::db::table("teams")
        .filter(laravel::db::col("id").eq(acme))
        .update(laravel::db::values! { deleted_at: laravel::now().timestamp() })
        .await?;
    let (status, body) = get(&app, &admin, &format!("/api/tags/label?scope=team:{acme}")).await;
    assert_eq!((status, body["code"].as_str()), (422, Some("unknown_alias")), "{body}");
    let (_, body) = get(&app, &admin, "/api/tags/label").await;
    let rows = body["data"].as_array().cloned().unwrap_or_default();
    assert!(
        rows.iter().all(|row| row["scope"]["id"] != json!(acme)),
        "a trashed owner still renders: {body}"
    );
    Ok(())
}

#[laravel::test(app = common::create)]
async fn popular_on_a_taggable_skips_its_trashed_records(app: Application) -> laravel::Result<()> {
    common::gates(&app);
    let tags = tags().await?;
    tags.define("label", |rules| rules)?;
    let admin = common::user(true).await?;
    let kept = common::article("Kept").await?;
    let gone = common::article("Gone").await?;
    tags_for_rust_laravel::Taggable::attach_tags(&kept, ["shown"], Some("label")).await?;
    tags_for_rust_laravel::Taggable::attach_tags(&gone, ["hidden"], Some("label")).await?;
    laravel::db::table("articles")
        .filter(laravel::db::col("id").eq(gone.id))
        .update(laravel::db::values! { deleted_at: laravel::now().timestamp() })
        .await?;
    let (status, body) = get(&app, &admin, "/api/tags/label/popular?on=article").await;
    assert_eq!(status, 200, "{body}");
    let slugs: Vec<&str> = body["data"].as_array().map_or_else(Vec::new, |rows| {
        rows.iter().filter_map(|row| row["slug"].as_str()).collect()
    });
    assert_eq!(slugs, ["shown"], "{body}");
    Ok(())
}

#[laravel::test(app = common::create)]
async fn blank_query_values_count_as_missing(app: Application) -> laravel::Result<()> {
    common::gates(&app);
    let world = world().await?;
    let admin = common::user(true).await?;
    for uri in [
        "/api/tags/label/popular?limit=",
        "/api/tags/label?per_page=&q=",
        "/api/tags/label/suggest?q=pri&limit=",
        "/api/tags/label?scope=",
    ] {
        let (status, body) = get(&app, &admin, uri).await;
        assert_eq!(status, 200, "{uri}: {body}");
    }
    // The id the database gave the team (sequences aren't reset between tests off SQLite).
    let padded = format!("/api/tags/label?scope=%20team:{}%20", world.acme.id);
    let (status, body) = get(&app, &admin, &padded).await;
    assert_eq!(status, 200, "{body}");
    Ok(())
}
