//! Boot checks, error rendering and reporting, and safety outside an application.

mod common;

use std::sync::{Arc, Mutex};

use laravel::testing::prelude::*;
use tags_for_rust_laravel::{TagsConfig, TagsError, tags};

#[laravel::test]
async fn invalid_settings_stop_the_app_naming_the_key() {
    for (key, value, named) in [
        (
            "TAGS_KEY_TYPE",
            if cfg!(feature = "uuid-keys") { "ulid" } else { "uuid" },
            "tags.key_type",
        ),
        ("TAGS_PRIMARY_KEY_TYPE", "int", "tags.primary_key_type"),
        (
            "TAGS_PRIMARY_KEY_TYPE",
            if cfg!(feature = "uuid-ids") { "ulid" } else { "uuid" },
            "tags.primary_key_type",
        ),
        ("TAGS_TABLES_TAGS", "labels", "tags.tables.tags"),
        ("TAGS_DEFAULT_TYPE", "Not A Name", "tags.default_type"),
        ("TAGS_TYPES", "[1]", "tags.types"),
        ("TAGS_NAMES_MAX_LENGTH", "0", "tags.names.max_length"),
        ("TAGS_SLUGS_SEPARATOR", "/", "tags.slugs.separator"),
        ("TAGS_HIERARCHY_MAX_DEPTH", "11", "tags.hierarchy.max_depth"),
        ("TAGS_SUGGEST_LIMIT", "999", "tags.suggest.limit"),
        ("TAGS_SCOPES", "nonsense", "tags.scopes"),
        ("TAGS_ROUTES_MAX_PER_PAGE", "0", "tags.routes.max_per_page"),
    ] {
        let built = std::panic::catch_unwind(|| common::create_with(&[(key, value)]));
        let message = match built {
            Err(panic) => panic
                .downcast_ref::<String>()
                .cloned()
                .or_else(|| panic.downcast_ref::<&str>().map(|text| (*text).to_owned()))
                .unwrap_or_default(),
            Ok(app) => app
                .boot()
                .await
                .map_or_else(|error| format!("{error:#}"), |()| String::new()),
        };
        assert!(message.contains(named), "{key}={value}: {message}");
    }
}

#[tokio::test]
async fn nothing_panics_outside_an_application() {
    let config = TagsConfig::current();
    assert_eq!(config.default_type().as_deref(), Some("tag"));
    assert!(matches!(tags().await, Err(TagsError::Framework(_))));
}

/// A server-side failure is reported like any other 5xx, as the PHP twin leaves its exceptions
/// reportable; a client error is not.
#[laravel::test]
async fn server_errors_are_reported() -> laravel::Result<()> {
    let seen = Arc::new(Mutex::new(Vec::<String>::new()));
    let sink = Arc::clone(&seen);
    let app = common::configure()
        .with_errors(move |errors, _| {
            let sink = Arc::clone(&sink);
            errors.report_all(move |error| sink.lock().unwrap().push(error.to_string()));
        })
        .create();
    app.scope(async || {
        laravel::report(TagsError::UnregisteredModel("Ghost".to_owned()));
        laravel::report(tags().await?.tag_type("nope").unwrap_err());
        Ok::<(), laravel::Error>(())
    })
    .await?;
    let seen = seen.lock().unwrap().clone();
    assert_eq!(seen.len(), 1, "{seen:?}");
    assert!(seen[0].contains("Ghost"), "{seen:?}");
    Ok(())
}

#[laravel::test(app = common::create)]
async fn errors_carry_a_code_and_a_translated_message(app: Application) -> laravel::Result<()> {
    let _ = &app;
    let error = tags().await?.tag_type("nope").unwrap_err();
    assert_eq!(error.error_code(), "unknown_tag_type");
    assert_eq!(laravel::Error::from(error).status(), 422);
    package_toolkit_for_rust_laravel::locale::set("sk");
    let error = tags().await?.tag_type("nope").unwrap_err();
    assert!(!error.to_string().contains("messages."), "{error}");
    assert_ne!(error.to_string(), "Unknown tag type [nope].");
    Ok(())
}

fn blank_default_type() -> Application {
    common::create_with(&[("TAGS_DEFAULT_TYPE", "")])
}

#[laravel::test(app = blank_default_type)]
#[allow(clippy::unused_async)]
async fn a_blank_default_type_is_unset_so_tag_applies(app: Application) -> laravel::Result<()> {
    let _ = &app;
    // Laravel Rust reads a blank variable as unset; "no default type" is set in code.
    assert_eq!(TagsConfig::current().default_type().as_deref(), Some("tag"));
    let mut config = TagsConfig::current();
    config.default_type = String::new();
    assert_eq!(config.default_type(), None);
    Ok(())
}

#[laravel::test(app = common::create)]
async fn the_type_messages_name_the_rust_api(app: Application) -> laravel::Result<()> {
    let _ = &app;
    let tags = tags().await?;
    tags.define("genre", |rules| rules)?;
    let error = tags.define("genre", |rules| rules).unwrap_err();
    let shown = error.to_string();
    assert!(!shown.contains("Tags::extend()"), "{shown}");
    assert!(shown.contains("tags().extend()"), "{shown}");
    assert!(shown.contains("TAGS_OVERRIDES"), "{shown}");
    Ok(())
}
