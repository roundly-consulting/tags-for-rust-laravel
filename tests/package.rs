//! The crate follows the package rules.

const DIR: &str = env!("CARGO_MANIFEST_DIR");

#[test]
fn runtime_dependencies_follow_the_policy() {
    testing_for_rust_laravel::deps::assert_runtime_deps_allowed(DIR, &["async-trait"]);
}

#[test]
fn the_manifest_keeps_the_package_rules() {
    testing_for_rust_laravel::manifest::assert_manifest_conforms(DIR);
}

#[test]
fn every_language_has_the_same_lines() {
    testing_for_rust_laravel::lang::assert_locales_match(DIR, &["en", "sk"]);
}

#[test]
fn the_manager_reaches_every_action() {
    testing_for_rust_laravel::api::assert_manager_reaches_every_action(DIR, 14);
}

#[test]
fn the_api_types_hosts_need_are_public() {
    // The scope and taggable reference, without a direct toolkit dependency.
    let _ = tags_for_rust_laravel::ModelRef::new("team", 1_i64);
    let _ = tags_for_rust_laravel::RefKey::Int(1);
    // The JSON resources, to render tags in the host's own responses.
    let _: Option<tags_for_rust_laravel::http::TagSummaryResource> = None;
    let _: Option<tags_for_rust_laravel::http::TagNodeResource> = None;
    let _: Option<tags_for_rust_laravel::http::TagTypeResource> = None;
    let _: Option<tags_for_rust_laravel::http::TagResource> = None;
    let _: Option<tags_for_rust_laravel::PopularTag> = None;
}
