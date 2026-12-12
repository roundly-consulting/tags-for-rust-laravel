//! The type registry: names, rules, defaults, extend and overrides.

// Its host fixtures are integer-keyed: the `uuid-keys` / `ulid-keys` builds run `string_keys.rs`.
#![cfg(not(any(feature = "uuid-keys", feature = "ulid-keys")))]

mod common;

use laravel::testing::prelude::*;
use tags_for_rust_laravel::{TagTypeRegistry, TypeSource, tags};

#[test]
fn names_are_validated() {
    let registry = TagTypeRegistry::new();
    for name in ["genre", "a", "with_underscore", "with-dash", "x1"] {
        assert!(registry.define(name, |rules| rules).is_ok(), "{name}");
    }
    for name in ["", "Genre", "1x", "has space", "dot.ted", &"x".repeat(65)] {
        assert_eq!(
            common::code(registry.define(name, |rules| rules)),
            "invalid_tag_type",
            "{name}"
        );
    }
}

// The registry needs the application for its translated errors, not for I/O.
#[allow(clippy::unused_async)]
#[laravel::test(app = common::create)]
async fn defining_a_type_twice_names_both_definers(app: Application) -> laravel::Result<()> {
    let _ = &app;
    let registry = TagTypeRegistry::new();
    registry.define("genre", |rules| rules)?;
    let error = registry.define("genre", |rules| rules).unwrap_err();
    assert_eq!(error.error_code(), "type_already_defined");
    assert_eq!(error.to_string().matches("types.rs").count(), 2, "{error}");
    Ok(())
}

#[test]
fn rules_settle_on_resolution() {
    let registry = TagTypeRegistry::new();
    registry
        .define("genre", |rules| rules.hierarchical(Some(9)).single().label("Genres"))
        .unwrap();
    registry
        .define("label", |rules| rules.max(Some(5)).free_form())
        .unwrap();
    let genre = registry.resolve("genre").unwrap();
    assert!(genre.hierarchical && genre.curated && genre.is_single());
    assert_eq!((genre.max_depth, genre.declared_max_depth), (Some(5), Some(9)));
    assert!(genre.is_clamped());
    assert_eq!(genre.label(), "Genres");
    assert_eq!(genre.source, TypeSource::Code);
    let label = registry.resolve("label").unwrap();
    assert!(!label.hierarchical && !label.curated);
    assert_eq!(label.max, Some(5));
    assert_eq!(label.label(), "Label");
}

#[test]
fn invalid_rules_throw_at_resolution() {
    let registry = TagTypeRegistry::new();
    registry
        .define("flat", |rules| rules.flat().stable_slugs(true).free_form())
        .unwrap();
    assert_eq!(common::code(registry.resolve("flat")), "invalid_tag_type");
    registry.define("zero", |rules| rules.max(Some(0))).unwrap();
    assert_eq!(common::code(registry.resolve("zero")), "invalid_tag_type");
    assert_eq!(common::code(registry.resolve("nope")), "unknown_tag_type");
}

#[test]
fn extend_applies_whenever_it_registers() {
    let registry = TagTypeRegistry::new();
    registry.extend("genre", |rules| rules.max(Some(3))).unwrap();
    assert_eq!(registry.orphan_adjustments(), vec!["genre".to_owned()]);
    registry
        .define("genre", tags_for_rust_laravel::TagTypeBuilder::flat)
        .unwrap();
    assert_eq!(registry.resolve("genre").unwrap().max, Some(3));
    assert_eq!(registry.orphan_adjustments(), [] as [std::string::String; 0]);
    registry
        .extend("genre", tags_for_rust_laravel::TagTypeBuilder::unlimited)
        .unwrap();
    assert_eq!(registry.resolve("genre").unwrap().max, None);
}

fn with_config_types() -> Application {
    common::create_with(&[
        (
            "TAGS_TYPES",
            r#"{"topic":{"label":{"en":"Topic","sk":"Téma"},"hierarchical":true,"max_depth":3,"curated":false,"on":["article"],"private":true}}"#,
        ),
        ("TAGS_OVERRIDES", r#"{"topic":{"max":2},"ghost":{"max":1}}"#),
    ])
}

fn without_default_type() -> Application {
    // A blank env value falls back to its default in Laravel Rust, so a host turns the default
    // type off in code.
    common::configure()
        .with_config(|config, _| config.section_mut::<tags_for_rust_laravel::TagsConfig>().default_type = String::new())
        .create()
}

#[laravel::test(app = without_default_type)]
async fn a_blank_default_type_requires_a_type_for_strings(app: Application) -> laravel::Result<()> {
    let _ = &app;
    let tags = tags().await?;
    assert!(tags.registry().default_type()?.is_none());
    let article = common::article("First").await?;
    assert_eq!(
        common::code(tags_for_rust_laravel::Taggable::attach_tags(&article, "Plain", None).await),
        "type_required"
    );
    Ok(())
}

#[laravel::test(app = with_config_types)]
async fn config_types_and_overrides_apply(app: Application) -> laravel::Result<()> {
    let _ = &app;
    let tags = tags().await?;
    let topic = tags.registry().resolve("topic")?;
    assert_eq!(topic.source, TypeSource::Config);
    assert_eq!(
        (topic.max_depth, topic.max, topic.curated, topic.private),
        (Some(3), Some(2), false, true)
    );
    assert_eq!(topic.on, vec!["Article".to_owned()]);
    assert_eq!(topic.label_in("sk"), "Téma");
    assert_eq!(tags.registry().orphan_adjustments(), vec!["ghost".to_owned()]);
    assert_eq!(
        common::code(tags.define("topic", |rules| rules)),
        "type_already_defined"
    );
    Ok(())
}

#[laravel::test(app = common::create)]
async fn the_default_type_is_implicit(app: Application) -> laravel::Result<()> {
    let _ = &app;
    let tags = tags().await?;
    assert_eq!(tags.registry().names(), vec!["tag".to_owned()]);
    let default = tags.registry().default_type()?.map(|found| found.source);
    assert_eq!(default, Some(TypeSource::Default));
    let article = common::article("First").await?;
    tags_for_rust_laravel::Taggable::attach_tags(&article, "Plain", None).await?;
    assert_eq!(
        common::names(&tags_for_rust_laravel::Taggable::tags_of(&article, "tag").await?),
        ["Plain"]
    );
    Ok(())
}
