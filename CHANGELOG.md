# Changelog

All notable changes to `tags-for-rust-laravel` are documented in this file. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and the project uses
[Semantic Versioning](https://semver.org/).

## Unreleased

### Added

- The Laravel Rust twin of `tags-for-laravel` 2.2.0: tag types (config, code and per-model
  overrides), translatable names and descriptions, per-locale slugs, colours and positions.
- Hierarchies with materialised paths: create under a parent, move, reorder, delete with
  `TagChildren` (refuse, promote, cascade), restore, and merge (`Tags::type()->merge()` as
  `tag_type(..)?.merge(..)`, with the `TagMerged` event), safe under concurrency.
- Tagging for any `Taggable` host model: attach, detach, sync, clear, per-type limits, tenant
  scopes, the `scopes::any/all/none` conditions and the query-builder `TagsFilter`.
- Suggest, popular (per model with `PopularOn`), tree and ancestor queries.
- The opt-in JSON API (`TAGS_ROUTES`) behind the host's `TagsGate`, with a request-guard option.
- `tags:types`, `tags:doctor` and `tags:repair` commands, events for every write, and `TagsFake`.
