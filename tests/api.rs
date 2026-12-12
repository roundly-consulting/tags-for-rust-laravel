//! The JSON API's behaviour, test for test the PHP twin's `ApiTest`.

// Its host fixtures are integer-keyed: the `uuid-keys` / `ulid-keys` builds run `string_keys.rs`.
#![cfg(not(any(feature = "uuid-keys", feature = "ulid-keys")))]

mod common;

use laravel::testing::prelude::*;
use serde_json::{Value, json};
use tags_for_rust_laravel::{Tag, TagChildren, Taggable, tags};

struct Api<'a> {
    app: &'a Application,
    user: common::User,
}

impl Api<'_> {
    async fn send(&self, method: &str, uri: &str, body: Option<Value>) -> (u16, Value) {
        let request = match method {
            "GET" => self.app.get(uri),
            "POST" => self.app.post(uri),
            "PATCH" => self.app.patch(uri),
            _ => self.app.delete(uri),
        }
        .header("accept", "application/json");
        let request = match body {
            Some(body) => request.json(body),
            None => request,
        };
        let response = request.acting_as(&self.user).await;
        (
            response.status().as_u16(),
            serde_json::from_str(&response.text()).unwrap_or(Value::Null),
        )
    }

    async fn get(&self, uri: &str) -> (u16, Value) {
        self.send("GET", uri, None).await
    }

    async fn post(&self, uri: &str, body: Value) -> (u16, Value) {
        self.send("POST", uri, Some(body)).await
    }

    async fn patch(&self, uri: &str, body: Value) -> (u16, Value) {
        self.send("PATCH", uri, Some(body)).await
    }

    async fn delete(&self, uri: &str) -> (u16, Value) {
        self.send("DELETE", uri, None).await
    }

    async fn raw(&self, uri: &str, body: String) -> (u16, Value) {
        let response = self
            .app
            .post(uri)
            .header("accept", "application/json")
            .header("content-type", "application/json")
            .body(body)
            .acting_as(&self.user)
            .await;
        (
            response.status().as_u16(),
            serde_json::from_str(&response.text()).unwrap_or(Value::Null),
        )
    }
}

fn count(body: &Value) -> usize {
    body["data"].as_array().map_or(0, Vec::len)
}

/// The PHP `beforeEach`: gates, the genre and label types, Music > Jazz.
async fn world(app: &Application, admin: bool) -> laravel::Result<(Api<'_>, Tag, Tag)> {
    common::gates(app);
    let tags = tags().await?;
    tags.define("genre", |rules| {
        rules
            .hierarchical(None)
            .single()
            .label([("en", "Genre"), ("sk", "Žáner")])
    })?;
    tags.define("label", |rules| rules.max(Some(5)))?;
    let genre = tags.tag_type("genre")?;
    let music = genre.make("Music").create().await?;
    let jazz = genre.make("Jazz").under(Some(&music)).create().await?;
    let user = common::user(admin).await?;
    Ok((Api { app, user }, music, jazz))
}

#[laravel::test(app = common::create)]
async fn lists_the_tags_of_a_type_filtered_and_sorted(app: Application) -> laravel::Result<()> {
    let (api, music, _) = world(&app, false).await?;
    let rock = tags()
        .await?
        .tag_type("genre")?
        .make([("en", "Rock"), ("sk", "Rock")])
        .create()
        .await?;
    let (status, body) = api.get("/api/tags/genre").await;
    assert_eq!(
        (status, count(&body), body["data"][0]["slug"].as_str()),
        (200, 3, Some("music"))
    );
    assert_eq!(count(&api.get("/api/tags/genre?filter[parent]=root").await.1), 2);
    let (_, body) = api.get(&format!("/api/tags/genre?filter[parent]={}", music.id)).await;
    assert_eq!((count(&body), body["data"][0]["slug"].as_str()), (1, Some("jazz")));
    for (uri, expected) in [
        ("/api/tags/genre?filter[parent]=junk".to_owned(), 0),
        ("/api/tags/genre?filter[depth]=2".to_owned(), 1),
        ("/api/tags/genre?filter[depth]=0002".to_owned(), 1),
        ("/api/tags/genre?filter[depth]=x".to_owned(), 0),
        ("/api/tags/genre?filter[depth]=40000".to_owned(), 0),
        ("/api/tags/genre?filter[depth]=99999999999".to_owned(), 0),
        ("/api/tags/genre?filter[search]=az".to_owned(), 1),
        (format!("/api/tags/genre?filter[ids]={},junk", rock.id), 1),
        ("/api/tags/genre?filter[ids]=junk".to_owned(), 0),
        ("/api/tags/genre?filter[slug]=rock,jazz".to_owned(), 2),
    ] {
        let (status, body) = api.get(&uri).await;
        assert_eq!((status, count(&body)), (200, expected), "{uri}");
    }
    assert_eq!(api.get("/api/tags/genre?sort=-name").await.1["data"][0]["slug"], "rock");
    assert_eq!(api.get("/api/tags/genre?sort=name").await.1["data"][0]["slug"], "jazz");
    let (status, body) = api.get("/api/tags/genre?sort=-usage_count,created_at&per_page=1").await;
    assert_eq!(
        (status, count(&body), body["meta"]["total"].as_i64()),
        (200, 1, Some(3))
    );
    assert_eq!(api.get("/api/tags/genre?per_page=1000").await.0, 422);
    assert_eq!(api.get("/api/tags/genre?filter[trashed]=with").await.0, 400);
    assert_eq!(api.get("/api/tags/genre?filter[nope]=x").await.0, 400);
    Ok(())
}

#[laravel::test(app = common::create)]
async fn managers_list_deleted_tags_on_request(app: Application) -> laravel::Result<()> {
    let (api, _, jazz) = world(&app, true).await?;
    tags()
        .await?
        .tag_type("genre")?
        .delete(&jazz, TagChildren::Refuse)
        .await?;
    assert_eq!(count(&api.get("/api/tags/genre").await.1), 1);
    assert_eq!(count(&api.get("/api/tags/genre?filter[trashed]=with").await.1), 2);
    let (_, body) = api.get("/api/tags/genre?filter[trashed]=only").await;
    assert_eq!((count(&body), body["data"][0]["slug"].as_str()), (1, Some("jazz")));
    Ok(())
}

#[laravel::test(app = common::create)]
async fn returns_a_tree_up_to_the_node_limit(app: Application) -> laravel::Result<()> {
    let (api, music, _) = world(&app, false).await?;
    let (status, body) = api.get("/api/tags/genre?tree=1").await;
    assert_eq!(status, 200);
    assert_eq!(body["data"][0]["slug"], "music");
    assert_eq!(body["data"][0]["children"][0]["slug"], "jazz");
    assert_eq!(body["data"][0]["children"][0]["parent_id"], json!(music.id));
    assert_eq!(api.get("/api/tags/label?tree=1").await.1["data"], json!([]));
    Ok(())
}

fn one_node() -> Application {
    common::create_with(&[("TAGS_ROUTES_MAX_TREE_NODES", "1")])
}

#[laravel::test(app = one_node)]
async fn a_tree_past_the_node_limit_is_refused(app: Application) -> laravel::Result<()> {
    let (api, _, _) = world(&app, false).await?;
    let (status, body) = api.get("/api/tags/genre?tree=1").await;
    assert_eq!((status, body["code"].as_str()), (422, Some("tree_too_large")));
    Ok(())
}

#[laravel::test(app = common::create)]
async fn shows_one_tag_by_key_or_slug_with_its_ancestors(app: Application) -> laravel::Result<()> {
    let (api, _, jazz) = world(&app, false).await?;
    let (status, body) = api.get("/api/tags/genre/jazz").await;
    assert_eq!(status, 200);
    assert_eq!(body["data"]["slug"], "jazz");
    assert_eq!(body["data"]["depth"], 2);
    assert_eq!(body["data"]["ancestors"][0]["slug"], "music");
    assert_eq!(body["data"]["scope"], Value::Null);
    assert!(body["data"].get("usage_count").is_none());
    assert_eq!(
        api.get(&format!("/api/tags/genre/{}", jazz.id)).await.1["data"]["slug"],
        "jazz"
    );
    for uri in [
        "/api/tags/genre/nope",
        "/api/tags/label/jazz",
        &format!("/api/tags/genre/{}", "9".repeat(30)),
    ] {
        let (status, body) = api.get(uri).await;
        assert_eq!((status, body["code"].as_str()), (404, Some("tag_not_found")), "{uri}");
    }
    Ok(())
}

// Integer tag keys only, as the PHP twin skips it for uuid/ulid keys.
#[cfg(not(any(feature = "ulid-ids", feature = "uuid-ids")))]
#[laravel::test(app = common::create)]
async fn managers_create_update_move_reorder_delete_and_restore(app: Application) -> laravel::Result<()> {
    let (api, music, jazz) = world(&app, true).await?;
    let (status, body) = api
        .post(
            "/api/tags/genre",
            json!({
                "name": {"en": "Bebop", "sk": "Bebop"},
                "description": {"en": "Fast."},
                "color": "#F24E29",
                "icon": "sax",
                "parent": jazz.id.to_string(),
                "position": 0,
            }),
        )
        .await;
    assert_eq!(status, 201, "{body}");
    assert_eq!(body["data"]["slug"], "bebop");
    assert_eq!(body["data"]["color"], "#f24e29");
    assert_eq!(body["data"]["depth"], 3);
    assert_eq!(body["data"]["usage_count"], 0);
    let created = body["data"]["id"].clone();
    let (status, body) = api
        .patch(
            &format!("/api/tags/genre/{created}"),
            json!({"name": {"en": "Bebop jazz"}, "color": null}),
        )
        .await;
    assert_eq!(status, 200);
    assert_eq!(body["data"]["name"], "Bebop jazz");
    assert_eq!(body["data"]["color"], Value::Null);
    assert_eq!(body["data"]["icon"], "sax");
    let (status, body) = api
        .post(&format!("/api/tags/genre/{created}/move"), json!({"parent": null}))
        .await;
    assert_eq!((status, body["data"]["depth"].as_i64()), (200, Some(1)));
    let (status, body) = api
        .post(
            "/api/tags/genre/reorder",
            json!({"parent": null, "order": [created.to_string(), music.id]}),
        )
        .await;
    assert_eq!((status, &body["data"][0]["id"]), (200, &created));
    let (status, body) = api.delete(&format!("/api/tags/genre/{}", music.id)).await;
    assert_eq!((status, body["code"].as_str()), (409, Some("tag_has_children")));
    let (status, body) = api
        .delete(&format!("/api/tags/genre/{}?children=reparent", music.id))
        .await;
    assert_eq!(status, 200);
    assert!(body["data"]["deleted_at"].is_string(), "{body}");
    let (status, body) = api
        .post(&format!("/api/tags/genre/{}/restore", music.id), json!({}))
        .await;
    assert_eq!(status, 200);
    assert!(body["data"].get("deleted_at").is_none(), "{body}");
    assert_eq!(
        api.delete(&format!("/api/tags/genre/{}?children=nope", music.id))
            .await
            .0,
        422
    );
    Ok(())
}

#[laravel::test(app = common::create)]
async fn restore_addresses_a_deleted_tag_by_slug(app: Application) -> laravel::Result<()> {
    let (api, _, _) = world(&app, true).await?;
    let genre = tags().await?.tag_type("genre")?;
    let rock = genre.make("Rock").create().await?;
    genre.delete(&rock, TagChildren::Refuse).await?;
    let (status, body) = api.post("/api/tags/genre/rock/restore", json!({})).await;
    assert_eq!((status, body["data"]["slug"].as_str()), (200, Some("rock")));
    assert!(!common::fresh(&rock).await?.trashed());
    assert_eq!(
        api.post("/api/tags/genre/jazz/restore", json!({})).await.1["data"]["slug"],
        "jazz"
    );
    let (status, body) = api.post("/api/tags/genre/polka/restore", json!({})).await;
    assert_eq!((status, body["code"].as_str()), (404, Some("tag_not_found")));
    Ok(())
}

#[laravel::test(app = common::create)]
async fn restore_by_slug_never_reaches_another_scope(app: Application) -> laravel::Result<()> {
    let (api, _, _) = world(&app, true).await?;
    let acme = common::team("Acme").await?;
    let globex = common::team("Globex").await?;
    let label = tags().await?.tag_type("label")?;
    let theirs_handle = label.within(Some(&common::team_ref(&globex)), true);
    let theirs = theirs_handle.make("Fax").create().await?;
    theirs_handle.delete(&theirs, TagChildren::Refuse).await?;
    let global = label.make("Telex").create().await?;
    label.delete(&global, TagChildren::Refuse).await?;
    for uri in [
        format!("/api/tags/label/fax/restore?scope=team:{}", acme.id),
        format!("/api/tags/label/telex/restore?scope=team:{}", acme.id),
        "/api/tags/label/fax/restore".to_owned(),
    ] {
        let (status, body) = api.post(&uri, json!({})).await;
        assert_eq!((status, body["code"].as_str()), (404, Some("tag_not_found")), "{uri}");
    }
    assert!(common::fresh(&theirs).await?.trashed() && common::fresh(&global).await?.trashed());
    let uri = format!("/api/tags/label/fax/restore?scope=team:{}", globex.id);
    assert_eq!(api.post(&uri, json!({})).await.1["data"]["slug"], "fax");
    assert_eq!(
        api.post("/api/tags/label/telex/restore", json!({})).await.1["data"]["slug"],
        "telex"
    );
    Ok(())
}

#[laravel::test(app = common::create)]
async fn restore_after_a_direct_delete_starts_clean(app: Application) -> laravel::Result<()> {
    let (api, _, _) = world(&app, true).await?;
    let article = common::article("a").await?;
    article.attach_tags(["live", "outdoor"], Some("label")).await?;
    let live = tags().await?.tag_type("label")?.find_or_fail("live").await?;
    tags()
        .await?
        .tag_type("label")?
        .delete(&live, TagChildren::Refuse)
        .await?;
    let (status, body) = api.post("/api/tags/label/live/restore", json!({})).await;
    assert_eq!((status, body["data"]["usage_count"].as_i64()), (200, Some(0)));
    assert_eq!(common::slugs(&article.tags_of("label").await?), ["outdoor"]);
    Ok(())
}

#[laravel::test(app = common::create)]
async fn form_encoded_position_is_honoured(app: Application) -> laravel::Result<()> {
    let (api, _, jazz) = world(&app, true).await?;
    let genre = tags().await?.tag_type("genre")?;
    genre.make("Rock").create().await?;
    let response = app
        .post("/api/tags/genre")
        .header("accept", "application/json")
        .form([("name[en]", "First"), ("position", "0")])
        .acting_as(&api.user)
        .await;
    assert_eq!(response.status().as_u16(), 201, "{}", response.text());
    assert_eq!(response.json()["data"]["position"], 0);
    let response = app
        .post(format!("/api/tags/genre/{}/move", jazz.id))
        .header("accept", "application/json")
        .form([("parent", ""), ("position", "0")])
        .acting_as(&api.user)
        .await;
    assert_eq!(response.json()["data"]["position"], 0, "{}", response.text());
    let (status, body) = api
        .post("/api/tags/genre", json!({"name": {"en": "Second"}, "position": "1"}))
        .await;
    assert_eq!((status, body["data"]["position"].as_i64()), (201, Some(1)));
    assert_eq!(
        common::slugs(&genre.roots().await?),
        ["jazz", "second", "first", "music", "rock"]
    );
    Ok(())
}

#[laravel::test(app = common::create)]
async fn positions_past_the_column_range_are_refused(app: Application) -> laravel::Result<()> {
    let (api, _, jazz) = world(&app, true).await?;
    let (status, body) = api
        .post(
            "/api/tags/genre",
            json!({"name": {"en": "Far"}, "position": 3_000_000_000_i64}),
        )
        .await;
    assert_eq!(status, 422);
    assert!(body["errors"].get("position").is_some(), "{body}");
    let (status, body) = api
        .post(
            &format!("/api/tags/genre/{}/move", jazz.id),
            json!({"parent": null, "position": 3_000_000_000_i64}),
        )
        .await;
    assert_eq!(status, 422);
    assert!(body["errors"].get("position").is_some(), "{body}");
    for (index, position) in ["1.0", "\"+1\"", "1e0"].into_iter().enumerate() {
        let body = format!("{{\"name\":{{\"en\":\"New {index}\"}},\"position\":{position}}}");
        let (status, body) = api.raw("/api/tags/genre", body).await;
        assert_eq!(
            (status, body["data"]["position"].as_i64()),
            (201, Some(1)),
            "{position} {body}"
        );
    }
    Ok(())
}

#[laravel::test(app = common::create)]
async fn appending_past_the_position_cap_never_500s(app: Application) -> laravel::Result<()> {
    let (api, _, jazz) = world(&app, true).await?;
    let max = i64::from(i32::MAX);
    assert_eq!(
        api.post("/api/tags/genre", json!({"name": {"en": "Last"}, "position": max}))
            .await
            .0,
        201
    );
    for (uri, body) in [
        ("/api/tags/genre".to_owned(), json!({"name": {"en": "Appended"}})),
        (
            "/api/tags/genre".to_owned(),
            json!({"name": {"en": "Inserted"}, "position": 0}),
        ),
        (format!("/api/tags/genre/{}/move", jazz.id), json!({"parent": null})),
    ] {
        let (status, body) = api.post(&uri, body).await;
        assert_eq!((status, body["code"].as_str()), (422, Some("invalid_tag")), "{uri}");
    }
    assert_eq!(Tag::query().count().await?, 3);
    Ok(())
}

#[laravel::test(app = common::create)]
async fn a_search_with_a_comma_is_one_term(app: Application) -> laravel::Result<()> {
    let (api, _, _) = world(&app, false).await?;
    let label = tags().await?.tag_type("label")?;
    label.make("Printer").create().await?;
    label.make("Salt, pepper").create().await?;
    for (term, expected) in [("zzz%2C%20qqq", 0), ("zzz,qqq", 0), ("salt%2C%20pep", 1), ("", 2)] {
        let (status, body) = api.get(&format!("/api/tags/label?filter[search]={term}")).await;
        assert_eq!((status, count(&body)), (200, expected), "{term}");
    }
    Ok(())
}

#[laravel::test(app = common::create)]
async fn clearing_one_locales_description_keeps_the_others(app: Application) -> laravel::Result<()> {
    let (api, _, _) = world(&app, true).await?;
    let rock = tags()
        .await?
        .tag_type("genre")?
        .make("Rock")
        .description([("en", "Loud."), ("sk", "Hlasné.")])
        .create()
        .await?;
    let uri = format!("/api/tags/genre/{}", rock.id);
    assert_eq!(api.patch(&uri, json!({"description": {"en": null}})).await.0, 200);
    assert_eq!(
        serde_json::to_value(common::fresh(&rock).await?.descriptions()).unwrap(),
        json!({"sk": "Hlasné."})
    );
    assert_eq!(
        api.patch(&uri, json!({"description": {"en": "Loud.", "sk": ""}}))
            .await
            .0,
        200
    );
    assert_eq!(
        serde_json::to_value(common::fresh(&rock).await?.descriptions()).unwrap(),
        json!({"en": "Loud."})
    );
    assert_eq!(api.patch(&uri, json!({"description": null})).await.0, 200);
    assert_eq!(
        serde_json::to_value(common::fresh(&rock).await?.descriptions()).unwrap(),
        json!({})
    );
    Ok(())
}

#[laravel::test(app = common::create)]
async fn store_of_a_deleted_name_moves_it_only_when_the_body_names_a_parent(app: Application) -> laravel::Result<()> {
    let (api, music, jazz) = world(&app, true).await?;
    let genre = tags().await?.tag_type("genre")?;
    genre.delete(&jazz, TagChildren::Refuse).await?;
    let (status, body) = api.post("/api/tags/genre", json!({"name": {"en": "Jazz"}})).await;
    assert_eq!(status, 201);
    assert_eq!(
        (&body["data"]["id"], &body["data"]["parent_id"]),
        (&json!(jazz.id), &json!(music.id))
    );
    genre.delete(&common::fresh(&jazz).await?, TagChildren::Refuse).await?;
    let (_, body) = api
        .post("/api/tags/genre", json!({"name": {"en": "Jazz"}, "parent": null}))
        .await;
    assert_eq!(
        (&body["data"]["id"], &body["data"]["parent_id"]),
        (&json!(jazz.id), &Value::Null)
    );
    assert_eq!(body["data"]["depth"], 1);
    Ok(())
}

// Integer tag keys only, as the PHP twin skips it for uuid/ulid keys.
#[cfg(not(any(feature = "ulid-ids", feature = "uuid-ids")))]
#[laravel::test(app = common::create)]
async fn move_and_store_accept_an_integer_parent(app: Application) -> laravel::Result<()> {
    let (api, music, jazz) = world(&app, true).await?;
    let (status, body) = api
        .post("/api/tags/genre", json!({"name": {"en": "Bebop"}, "parent": jazz.id}))
        .await;
    assert_eq!((status, body["data"]["depth"].as_i64()), (201, Some(3)));
    let created = body["data"]["id"].clone();
    let (_, body) = api
        .post(&format!("/api/tags/genre/{created}/move"), json!({"parent": music.id}))
        .await;
    assert_eq!(
        (body["data"]["depth"].as_i64(), &body["data"]["parent_id"]),
        (Some(2), &json!(music.id))
    );
    Ok(())
}

#[laravel::test(app = common::create)]
async fn readers_cannot_write(app: Application) -> laravel::Result<()> {
    let (api, _, _) = world(&app, false).await?;
    assert_eq!(
        api.post("/api/tags/genre", json!({"name": {"en": "Bebop"}})).await.0,
        403
    );
    assert_eq!(
        api.patch("/api/tags/genre/jazz", json!({"color": "#000000"})).await.0,
        403
    );
    assert_eq!(api.delete("/api/tags/genre/jazz").await.0, 403);
    assert_eq!(
        api.post("/api/tags/genre/jazz/move", json!({"parent": null})).await.0,
        403
    );
    assert_eq!(api.post("/api/tags/genre/reorder", json!({"order": []})).await.0, 403);
    assert_eq!(api.post("/api/tags/genre/jazz/restore", json!({})).await.0, 403);
    Ok(())
}

#[laravel::test(app = common::create)]
async fn the_body_is_validated(app: Application) -> laravel::Result<()> {
    let (api, _, jazz) = world(&app, true).await?;
    let (status, body) = api.post("/api/tags/genre", json!({})).await;
    assert_eq!(status, 422);
    assert!(body["errors"].get("name").is_some(), "{body}");
    assert_eq!(api.post("/api/tags/genre", json!({"name": {"en": ""}})).await.0, 422);
    let (status, body) = api
        .post("/api/tags/genre", json!({"name": {"en": "a".repeat(65)}}))
        .await;
    assert_eq!(status, 422);
    assert!(body["errors"].get("name.en").is_some(), "{body}");
    for (uri, payload, code, expected) in [
        (
            "/api/tags/genre".to_owned(),
            json!({"name": {"en": "Ok"}, "color": "red"}),
            "invalid_tag",
            422,
        ),
        (
            "/api/tags/genre".to_owned(),
            json!({"name": {"en": "Jazz"}}),
            "duplicate_tag",
            409,
        ),
        (
            "/api/tags/label".to_owned(),
            json!({"name": {"en": "X"}, "slug": {"en": "x"}}),
            "invalid_tag",
            422,
        ),
        (
            "/api/tags/genre".to_owned(),
            json!({"name": {"en": "Deep"}, "parent": "999999"}),
            "tag_not_found",
            422,
        ),
        (
            "/api/tags/genre/reorder".to_owned(),
            json!({"order": ["999999"]}),
            "tag_not_found",
            422,
        ),
        (
            "/api/tags/genre/music/move".to_owned(),
            json!({"parent": jazz.id.to_string()}),
            "invalid_hierarchy",
            422,
        ),
    ] {
        let (status, body) = api.post(&uri, payload).await;
        assert_eq!((status, body["code"].as_str()), (expected, Some(code)), "{uri} {body}");
    }
    let (status, body) = api.post("/api/tags/genre/jazz/move", json!({})).await;
    assert_eq!(status, 422);
    assert!(body["errors"].get("parent").is_some(), "{body}");
    let (status, body) = api.post("/api/tags/genre", json!({"name": {"en": "Jazz"}})).await;
    assert_eq!(
        (status, body),
        (
            409,
            json!({"message": "A tag with the slug [jazz] in [en] already exists.", "code": "duplicate_tag"})
        )
    );
    let (status, body) = api.get("/api/tags/nope").await;
    assert_eq!(
        (status, body),
        (
            404,
            json!({"message": "Unknown tag type [nope].", "code": "unknown_tag_type"})
        )
    );
    Ok(())
}

#[laravel::test(app = common::create)]
async fn suggests_and_lists_popular_tags(app: Application) -> laravel::Result<()> {
    let (api, _, _) = world(&app, false).await?;
    let label = tags().await?.tag_type("label")?;
    label.make("Live").create().await?;
    label.make("Liverpool").create().await?;
    common::article("a")
        .await?
        .attach_tags(["liverpool"], Some("label"))
        .await?;
    let (status, body) = api.get("/api/tags/label/suggest?q=liv").await;
    assert_eq!(
        (status, count(&body), body["data"][0]["slug"].as_str()),
        (200, 2, Some("liverpool"))
    );
    assert_eq!(count(&api.get("/api/tags/label/suggest?q=liv&limit=1").await.1), 1);
    let (status, body) = api.get("/api/tags/label/suggest").await;
    assert_eq!(status, 422);
    assert!(body["errors"].get("q").is_some(), "{body}");
    assert_eq!(
        api.get(&format!("/api/tags/label/suggest?q={}", "a".repeat(65)))
            .await
            .0,
        422
    );
    assert_eq!(api.get("/api/tags/label/suggest?q=a&limit=51").await.0, 422);
    let (_, body) = api.get("/api/tags/label/popular").await;
    assert_eq!((count(&body), body["data"][0]["slug"].as_str()), (1, Some("liverpool")));
    assert_eq!(count(&api.get("/api/tags/label/popular?on=article&limit=5").await.1), 1);
    assert_eq!(count(&api.get("/api/tags/label/popular?on=note").await.1), 0);
    let (status, body) = api.get("/api/tags/label/popular?on=App%5CModels%5CArticle").await;
    assert_eq!((status, body["code"].as_str()), (422, Some("unknown_alias")));
    Ok(())
}

#[laravel::test(app = common::create)]
async fn index_links_keep_the_query_string(app: Application) -> laravel::Result<()> {
    let (api, _, _) = world(&app, true).await?;
    let team = common::team("Acme").await?;
    let label = tags()
        .await?
        .tag_type("label")?
        .within(Some(&common::team_ref(&team)), true);
    for index in 1..=25 {
        label.make(format!("Printer {index:02}")).create().await?;
    }
    let query = format!(
        "scope=team:{}&scope_only=1&filter[search]=pr&sort=name&per_page=10",
        team.id
    );
    let (status, first) = api.get(&format!("/api/tags/label?{query}")).await;
    assert_eq!((status, first["meta"]["total"].as_i64()), (200, Some(25)), "{first}");
    let next = first["links"]["next"].as_str().unwrap_or_default().to_owned();
    let decoded = next.replace("%5B", "[").replace("%5D", "]").replace("%3A", ":");
    for part in [
        format!("scope=team:{}", team.id),
        "scope_only=1".to_owned(),
        "filter[search]=pr".to_owned(),
        "sort=name".to_owned(),
        "per_page=10".to_owned(),
        "page=2".to_owned(),
    ] {
        assert!(decoded.contains(&part), "{part} in {decoded}");
    }
    let path = next.find("/api/").map_or(next.as_str(), |at| &next[at..]);
    let (_, second) = api.get(path).await;
    assert_eq!(second["meta"]["current_page"], 2);
    assert_eq!(second["data"][0]["slug"], "printer-11");
    Ok(())
}
