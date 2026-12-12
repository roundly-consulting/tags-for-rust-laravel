//! The PHP twin's contract fixtures: the tables' SQLite schema and the JSON API's wire over a
//! fixed scenario (catalog, tree, tagging, merge, errors). The fixtures come from bigint keys, as
//! in the PHP twin, so the `ulid-ids` / `uuid-ids` builds skip them.

// Its host fixtures are integer-keyed: the `uuid-keys` / `ulid-keys` builds run `string_keys.rs`.
#![cfg(not(any(feature = "uuid-keys", feature = "ulid-keys")))]
#![cfg(not(any(feature = "ulid-ids", feature = "uuid-ids")))]

mod common;

use common::{Article, Team, User};
use laravel::testing::prelude::*;
use serde_json::{Map, Value, json};
use tags_for_rust_laravel::{Tag, TagChildren, Taggable, tags};

#[laravel::test(app = common::create)]
async fn the_schema_matches_the_php_twin(app: Application) -> laravel::Result<()> {
    let _ = &app;
    // The golden is the PHP twin's SQLite schema; the PostgreSQL leg checks behaviour only.
    if laravel::db::default_connection()?.driver() != laravel::db::Driver::Sqlite {
        return Ok(());
    }
    testing_for_rust_laravel::schema::assert_matches_golden(
        common::DIR,
        "contract/schema.sqlite.json",
        &["tags", "taggables", "tag_locks"],
    )
    .await
}

/// Tag keys relative to the scenario's first tag, team keys relative to its team (the PHP
/// `tagsNormaliseIds`).
fn normalise(value: &mut Value, tag: i64, team: i64, scope: bool) {
    match value {
        Value::Object(map) => {
            for (key, item) in map.iter_mut() {
                match item {
                    Value::Object(_) | Value::Array(_) => normalise(item, tag, team, key == "scope"),
                    Value::Number(number) if key == "id" || key == "parent_id" => {
                        if let Some(id) = number.as_i64() {
                            *item = json!(id - if scope { team } else { tag } + 1);
                        }
                    }
                    _ => {}
                }
            }
        }
        Value::Array(items) => items.iter_mut().for_each(|item| normalise(item, tag, team, false)),
        _ => {}
    }
}

struct Scenario<'a> {
    app: &'a Application,
    user: &'a User,
    steps: Vec<Value>,
}

impl Scenario<'_> {
    async fn record(&mut self, label: &str, method: &str, uri: &str, body: Value) -> Value {
        let request = match method {
            "GET" => self.app.get(uri),
            "POST" => self.app.post(uri),
            "PATCH" => self.app.patch(uri),
            _ => self.app.delete(uri),
        };
        let request = request.header("accept", "application/json");
        let request = if method == "GET" { request } else { request.json(body) };
        let response = request.acting_as(self.user).await;
        let json =
            serde_json::from_str(&response.text()).unwrap_or_else(|_| json!({"step": label, "raw": response.text()}));
        self.steps.push(json!({
            "step": label,
            "method": method,
            "status": response.status().as_u16(),
            "body": json,
        }));
        json
    }
}

fn key(tag: &Tag) -> String {
    tag.key_text()
}

// One scenario, step for step the PHP twin's, so the golden reads top to bottom.
#[allow(clippy::too_many_lines)]
#[laravel::test(app = common::create)]
async fn the_api_matches_the_php_twin(app: Application) -> laravel::Result<()> {
    app.travel_to(common::contract_now());
    common::gates(&app);
    let handle = tags().await?;
    handle.define("genre", |rules| {
        rules
            .hierarchical(None)
            .single()
            .label([("en", "Genre"), ("sk", "Žáner")])
    })?;
    handle.define("label", |rules| rules.max(Some(5)).free_form())?;
    let user = common::user(true).await?;
    let team: Team = common::team("Acme").await?;
    let article: Article = common::article("First").await?;

    let genre = handle.tag_type("genre")?;
    let music = genre.make([("en", "Music"), ("sk", "Hudba")]).create().await?;
    let jazz = genre
        .make("Jazz")
        .under(Some(&music))
        .color(Some("#AA00FF"))
        .icon(Some("sax"))
        .create()
        .await?;
    let rock = genre.make([("en", "Rock")]).under(Some(&music)).create().await?;
    let base = music.id;

    let mut run = Scenario {
        app: &app,
        user: &user,
        steps: Vec::new(),
    };
    let none = || json!({});
    run.record("types", "GET", "/api/tag-types", none()).await;
    run.record("type", "GET", "/api/tag-types/genre", none()).await;
    run.record("type missing", "GET", "/api/tag-types/nope", none()).await;
    run.record("index", "GET", "/api/tags/genre", none()).await;
    run.record("index sorted", "GET", "/api/tags/genre?sort=-name&per_page=2", none())
        .await;
    run.record(
        "index filtered",
        "GET",
        &format!("/api/tags/genre?filter[parent]={base}&include=translations"),
        none(),
    )
    .await;
    run.record("tree", "GET", "/api/tags/genre?tree=1", none()).await;
    run.record("show by slug", "GET", "/api/tags/genre/jazz", none()).await;
    run.record(
        "show by key",
        "GET",
        &format!("/api/tags/genre/{}?include=ancestors", key(&rock)),
        none(),
    )
    .await;
    run.record("show missing", "GET", "/api/tags/genre/nope", none()).await;
    let created = run
        .record(
            "store",
            "POST",
            "/api/tags/genre",
            json!({
                "name": {"en": "Bebop", "sk": "Bibap"},
                "description": {"en": "Fast."},
                "parent": key(&jazz),
                "color": "#00FF00",
            }),
        )
        .await;
    let bebop = created["data"]["id"].as_i64().unwrap_or_default();
    run.record(
        "store duplicate",
        "POST",
        "/api/tags/genre",
        json!({"name": {"en": "Jazz"}}),
    )
    .await;
    run.record(
        "store bad color",
        "POST",
        "/api/tags/genre",
        json!({"name": {"en": "Ok"}, "color": "red"}),
    )
    .await;
    run.record(
        "store too deep parent missing",
        "POST",
        "/api/tags/genre",
        json!({"name": {"en": "Deep"}, "parent": "999999"}),
    )
    .await;
    run.record(
        "update",
        "PATCH",
        &format!("/api/tags/genre/{bebop}"),
        json!({"name": {"en": "Hard bop"}, "color": null}),
    )
    .await;
    run.record(
        "move",
        "POST",
        &format!("/api/tags/genre/{bebop}/move"),
        json!({"parent": null}),
    )
    .await;
    run.record(
        "move cycle",
        "POST",
        "/api/tags/genre/music/move",
        json!({"parent": key(&jazz)}),
    )
    .await;
    run.record(
        "reorder",
        "POST",
        "/api/tags/genre/reorder",
        json!({"parent": null, "order": [bebop.to_string(), base.to_string()]}),
    )
    .await;
    run.record("delete with children", "DELETE", "/api/tags/genre/music", json!([]))
        .await;
    run.record(
        "delete reparent",
        "DELETE",
        "/api/tags/genre/music?children=reparent",
        json!([]),
    )
    .await;
    run.record("restore", "POST", "/api/tags/genre/music/restore", json!([]))
        .await;

    article
        .attach_tags(["Salt", "Pepper", "Salt & pepper"], Some("label"))
        .await?;
    let label = handle.tag_type("label")?;
    let local = label
        .within(Some(&common::team_ref(&team)), true)
        .make("Local")
        .create()
        .await?;
    run.record("suggest", "GET", "/api/tags/label/suggest?q=sal", none())
        .await;
    run.record("popular", "GET", "/api/tags/label/popular?limit=2", none())
        .await;
    run.record(
        "scoped index",
        "GET",
        &format!("/api/tags/label?scope=team:{}", team.id),
        none(),
    )
    .await;
    run.record(
        "scoped only",
        "GET",
        &format!("/api/tags/label?scope=team:{}&scope_only=1", team.id),
        none(),
    )
    .await;

    let salt = label.find_or_fail("salt").await?;
    let pepper = label.find_or_fail("pepper").await?;
    let merge = label.merge(&salt, &pepper, TagChildren::Refuse).await?;
    let slugs: Vec<String> = article
        .tags_of("label")
        .await?
        .iter()
        .filter_map(Tag::slug_text)
        .collect();
    run.steps.push(json!({
        "step": "merge",
        "merge": {
            "into": merge.into.slug_text(),
            "moved": merge.moved,
            "deduplicated": merge.deduplicated,
            "from_trashed": merge.from.trashed(),
        },
        "tags": slugs,
    }));
    run.record("popular after merge", "GET", "/api/tags/label/popular", none())
        .await;
    run.record(
        "local tag",
        "GET",
        &format!("/api/tags/label/{}?scope=team:{}", key(&local), team.id),
        none(),
    )
    .await;

    let mut steps = Value::Array(run.steps);
    normalise(&mut steps, base, team.id, false);
    let mut actual = Map::new();
    actual.insert("base".to_owned(), json!({"tag": 1, "team": 1}));
    actual.insert("steps".to_owned(), steps);
    testing_for_rust_laravel::goldens::assert_json_matches(common::DIR, "contract/api.json", &Value::Object(actual));
    Ok(())
}
