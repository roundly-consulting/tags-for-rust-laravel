# Changelog

All notable changes to `tags-for-rust-laravel` are documented in this file. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and the project uses
[Semantic Versioning](https://semver.org/).

## 0.2.0 - 2026-12-17

### Changed

- Builds on Laravel Rust 0.4 (`laravel-rust = "0.4"`) and the 0.2 line of package-toolkit, enums,
  translatable, sluggable and query-builder.
- **Breaking:** with `ulid-ids` / `ulid-keys`, `TagId` and `HostKey` are `laravel::str::Ulid` (lower case
  on bind, store, display and serde) instead of the toolkit's removed `LowerUlid`. Host keys still read
  in one case only (mixed case is refused, now pinned); tag keys still read in any case.

## 0.1.0 - 2026-12-16

### Fixed

- `Tags::attach` / `detach` / `sync` / `clear`, `for_taggable` writes and the `AttachTags` /
  `SyncTags` actions refuse a model not registered with `taggable::<M>()` (`UnregisteredModel`).
- A reparented subtree (a delete with `TagChildren::Reparent` under a trashed grandparent) keeps
  its relative depths.
- `with_descendants` and the scope subqueries skip trashed descendants; popular `on` a model and
  the API skip trashed host rows and trashed scope owners.
- The JSON API authenticates before it throttles, so a request guard's user gets the per-user
  limit; blank query values count as missing.
- Merging and deleting popular tags stays linear (sets instead of list scans).
- Tagging an unregistered model is refused (`UnregisteredModel`).
- A host listener failing after the commit no longer fails a stored write: it is reported.
- The type messages name the Rust API (`tags().extend()`, `TAGS_OVERRIDES`).

### Added

- `tags:indexes [--dry-run]` creates a later locale's slug index; the doctor points at it.
- `Tag::of_type`, `within`, `global`, `roots`, `descendants_of` and `ordered`, the PHP scopes.
- `popular_with_counts` (`PopularTag`), public HTTP resource structs, and `ModelRef`/`RefKey`
  re-exports.
- UUID and ULID tagged records and scope owners, as in PHP: the `uuid-keys` / `ulid-keys`
  feature types `taggable_id` and `scope_id` (`TAGS_KEY_TYPE`); `HostKey`, `host_key_type()` and
  `parse_host_key()` name the build's type, the setting takes PHP's spellings, and the doctor's
  key check compares models with it.

### Changed

- Builds on Laravel Rust 0.3 (`laravel-rust = "0.3"`); migrations take 0.3's `Transaction`.
- ULIDs are the toolkit's `LowerUlid`: with `ulid-ids`, `TagId` (so `tags.id`, `parent_id`, `tag_id` and the
  materialised `path`), and with `ulid-keys`, `HostKey` (`taggable_id`, `scope_id`) are bound and stored lower case,
  as PHP's `HasUlids` writes them, so rows and paths the PHP twin wrote match on PostgreSQL and SQLite. A tag key
  reads in any case; a host key in either single case, never mixed. Keyset walks keep their "did not move past"
  guard; rows an earlier upper-case writer left need a one-time `lower(...)` update.
- **Breaking:** host models say whether they are soft-deleted through the toolkit's `SoftDeletable`
  (re-exported) instead of the crate guessing from a `deleted_at` column. `Taggable` requires it, and so do
  `TagsServiceProvider::scope::<M>()` and `PopularOn::of::<M>()`; `PopularOn::soft_deletes: bool` is now
  `deleted_at: Option<&str>`. A soft-delete column of another name (`DELETED_AT = Some("removed_at")`) is
  honoured, and a model with a `deleted_at` column that isn't soft-deleted is no longer filtered. Hosts add
  `impl SoftDeletable for Article { const DELETED_AT: Option<&'static str> = Some("deleted_at"); }`, or `{}`.
- `TagFactory::within` returns a `Result` instead of panicking on a key that isn't an integer.

### Added

- The Laravel Rust twin of `tags-for-laravel` 2.2.0: tag types (config, code and per-model
  overrides), translatable names and descriptions, per-locale slugs, colours and positions.
- Hierarchies with materialised paths: create under a parent, move, reorder, delete with
  `TagChildren` (refuse, reparent, delete), restore, and merge (`Tags::type()->merge()` as
  `tag_type(..)?.merge(..)`, with the `TagMerged` event), safe under concurrency.
- Tagging for any `Taggable` host model: attach, detach, sync, clear, per-type limits, tenant
  scopes, the `scopes::any/all/none` conditions and the query-builder `TagsFilter`.
- Suggest, popular (per model with `PopularOn`), tree and ancestor queries.
- The opt-in JSON API (`TAGS_ROUTES`) behind the host's `TagsGate`, with a request-guard option.
- `tags:types`, `tags:doctor` and `tags:repair` commands, events for every write, and `TagsFake`.
