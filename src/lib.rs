//! Typed tags for Laravel Rust, the twin of `tags-for-laravel`: tag types with rules, per-locale
//! names and slugs, trees, scopes, merges, a recording fake and an opt-in JSON API.
//!
//! The public API comes in three layers that run the same code:
//!
//! - [`tags()`]: the facade stand-in, a [`Tags`] handle over the [`TagsApi`] contract in the
//!   container (a test can swap in [`TagsFake`]);
//! - [`TagsManager`]: the contract's implementation, for dependency injection;
//! - [`actions`]: the use cases themselves.
//!
//! Register [`TagsServiceProvider`] with your taggable models:
//!
//! ```ignore
//! Application::configure().with_providers(|providers| {
//!     providers.add(TagsServiceProvider::new().taggable::<Article>("article"));
//! });
//! ```

pub mod actions;
mod commands;
mod config;
mod contract;
pub mod data;
mod doctor;
mod enums;
mod error;
pub mod events;
mod fake;
mod filter;
mod handle;
mod hosts;
pub mod http;
mod keys;
mod manager;
mod models;
mod names;
mod provider;
mod queries;
mod rule;
pub mod scopes;
mod support;
mod types;

pub use config::TagsConfig;
pub use contract::TagsApi;
pub use doctor::Doctor;
pub use enums::{FindingSeverity, TagChildren, TagOperation, TypeSource};
/// Re-exported for the enums' `label()` and `options()`, so hosts need no enums line.
pub use enums_for_rust_laravel::Helpers;
pub use error::{Message, TagsError};
pub use fake::{Outcome, RecordedTagOperation, TagsFake};
pub use filter::TagsFilter;
pub use handle::{TagBuilder, TagEditor, TaggableTags, Tags, TypeTags};
pub use hosts::{Taggable, TaggableRef};
pub use http::TagsGate;
pub use keys::{HostKey, TagId, TagKey, host_key_type, parse_host_key, primary_key_type};
pub use manager::TagsManager;
pub use models::{Tag, TagFactory, TagLock, TagLockFactory, Tagging};
pub use names::{normalize as normalize_name, slugify};
/// Re-exported for your own [`TagsGate`] (`#[async_trait] impl TagsGate for …`).
pub use package_toolkit_for_rust_laravel::async_trait;
/// The host-model soft-delete hook every [`Taggable`] and scope model implements
/// (`impl SoftDeletable for Concert {}`).
pub use package_toolkit_for_rust_laravel::database::SoftDeletable;
/// The scope and taggable references (re-exported from the toolkit).
pub use package_toolkit_for_rust_laravel::reference::{ModelRef, RefKey};
pub use provider::TagsServiceProvider;
pub use queries::{PopularOn, PopularTag};
pub use rule::TagsRule;
pub use scopes::{HostColumns, TagFilter};
pub use support::{path, scope_key};
pub use types::{Label, TagType, TagTypeBuilder, TagTypeRegistry};

/// The translation namespace: `tags::messages.not_found`.
pub const NAMESPACE: &str = "tags";

/// The package's API, as registered in the container: the manager, or a fake in tests.
///
/// # Errors
///
/// [`TagsError::Framework`] holding the toolkit's
/// [`NoApplication`](package_toolkit_for_rust_laravel::app::NoApplication) outside a running
/// application (never a panic), or the container's error before the provider registered the API.
pub async fn tags() -> Result<Tags, TagsError> {
    let api = package_toolkit_for_rust_laravel::app::resolve::<dyn TagsApi>().await?;
    Ok(Tags::new(api.into()))
}
