<!-- roundly-hero:start -->
<p align="center">
  <a href="https://roundly-consulting.com/open-source/docs/tags-for-rust-laravel?utm_source=github&utm_medium=readme&utm_campaign=open-source&utm_content=tags-for-rust-laravel">
    <img src="https://raw.githubusercontent.com/roundly-consulting/tags-for-rust-laravel/main/art/hero.png" alt="Tags for Rust Laravel — Roundly open source" width="100%">
  </a>
</p>
<!-- roundly-hero:end -->

<!-- roundly-badges:start -->
<p align="center">
  <a href="https://crates.io/crates/tags-for-rust-laravel"><img src="https://img.shields.io/crates/v/tags-for-rust-laravel?style=flat-square&label=release" alt="Latest release"></a>
  <a href="https://docs.rs/tags-for-rust-laravel"><img src="https://img.shields.io/docsrs/tags-for-rust-laravel?style=flat-square&label=docs.rs" alt="docs.rs"></a>
  <a href="https://github.com/roundly-consulting/tags-for-rust-laravel/actions/workflows/run-tests.yml"><img src="https://img.shields.io/github/actions/workflow/status/roundly-consulting/tags-for-rust-laravel/run-tests.yml?branch=main&style=flat-square&label=tests" alt="Tests"></a>
  <a href="https://github.com/roundly-consulting/tags-for-rust-laravel/actions/workflows/lint.yml"><img src="https://img.shields.io/github/actions/workflow/status/roundly-consulting/tags-for-rust-laravel/lint.yml?branch=main&style=flat-square&label=lint" alt="Lint"></a>
  <a href="https://donate.stripe.com/dRmeVe8FX5PF1Qd9pXcEw00"><img src="https://img.shields.io/badge/donate-support%20our%20open%20source-F24E29?style=flat-square&logo=stripe&logoColor=white" alt="Donate"></a>
  <a href="https://www.patreon.com/cw/roundly"><img src="https://img.shields.io/badge/patreon-become%20a%20patron-F96854?style=flat-square&logo=patreon&logoColor=white" alt="Patreon"></a>
  <a href="https://roundly-consulting.com/support-us?utm_source=github&utm_medium=readme&utm_campaign=open-source&utm_content=tags-for-rust-laravel#crypto"><img src="https://img.shields.io/badge/crypto-BTC%20%C2%B7%20ETH%20%C2%B7%20BNB%20%C2%B7%20SOL-F7931A?style=flat-square&logo=bitcoin&logoColor=white" alt="Crypto"></a>
</p>
<!-- roundly-badges:end -->

# Tags for Rust Laravel

Typed tags for Laravel Rust: translatable names with per-locale slugs, category trees, team-scoped
tags, merges, autocomplete and a JSON API. The Rust twin of
[tags-for-laravel](https://github.com/roundly-consulting/tags-for-laravel), on the same tables.

## Installation

Requires Rust 1.99 and Laravel Rust 0.4.

```bash
cargo add tags-for-rust-laravel
cargo add translatable-for-rust-laravel
cargo add sluggable-for-rust-laravel
cargo add query-builder-for-rust-laravel
```

Your app adds the translatable, sluggable and query-builder providers before the tags one;
`async_trait`, for your own `TagsGate`, is re-exported at the crate root. The
crate's `sqlite`, `postgres` and `mysql` features are for its standalone builds, tests and
docs.rs only: your app's own `laravel-rust` driver feature (`database-postgres`, `database-mysql`
or `database-sqlite`) completes the build. Tagged records and scope owners with UUID or ULID keys
(`TAGS_KEY_TYPE`) take a key feature:

```toml
tags-for-rust-laravel = { version = "0.1", features = ["uuid-keys"] } # or "ulid-keys"
```

## Usage

Make a model taggable and register it with the provider:

```rust
use tags_for_rust_laravel::{SoftDeletable, Taggable, TagsServiceProvider};

impl Taggable for Concert {}
impl SoftDeletable for Concert {} // never soft-deleted; else DELETED_AT = Some("deleted_at")

providers.add(TagsServiceProvider::new().taggable::<Concert>("concert"));
```

Declare your types, build a tree, tag, query and suggest:

```rust
use tags_for_rust_laravel::{HostColumns, TagFilter, Taggable, scopes, tags};

let tags = tags().await?;

// Declare your tag types once, at boot
tags.define("genre", |rules| rules.hierarchical(None).single())?; // a curated category tree, one per model
tags.define("label", |rules| rules.max(Some(5)).free_form())?;    // free-form labels, up to five

// Build the tree (names are translatable; a plain string is the current locale)
let genre = tags.tag_type("genre")?;
let music = genre.make([("en", "Music"), ("sk", "Hudba")]).color(Some("#f24e29")).create().await?;
let jazz = genre.make("Jazz").under(Some(&music)).create().await?;

// Tag any Taggable model
concert.sync_tags(&jazz, Some("genre")).await?;
concert.attach_tags(["Live", "Outdoor"], Some("label")).await?; // unknown labels are created on the fly

// Query: "music" also matches everything under it
let under_music = TagFilter::new(["music"]).of_type("genre").with_descendants();
let condition = scopes::any(&HostColumns::of::<Concert>(), &under_music).await?;
let concerts = Concert::query().filter(condition).get().await?;

// Read
let genre_of = concert.tag_of("genre").await?;   // Jazz
let labels = concert.tags_of("label").await?;    // Live, Outdoor

// Autocomplete and popularity
let suggestions = tags.tag_type("label")?.suggest("liv", None).await?; // prefix matches first, in every locale
let popular = tags.tag_type("label")?.popular(Some(10), None).await?;
```

<!-- roundly-docs:start -->
## Documentation

The full documentation (configuration, every feature and its API, and testing) lives on our
website: **[roundly-consulting.com/open-source/docs/tags-for-rust-laravel](https://roundly-consulting.com/open-source/docs/tags-for-rust-laravel?utm_source=github&utm_medium=readme&utm_campaign=open-source&utm_content=tags-for-rust-laravel)**

Release notes are in [CHANGELOG.md](CHANGELOG.md). To contribute, see the
[contributing guide](https://github.com/roundly-consulting/.github/blob/main/CONTRIBUTING.md).
<!-- roundly-docs:end -->

<!-- roundly-support:start -->
## Support our work

This crate is free and open source, built and maintained by
[Roundly Consulting](https://roundly-consulting.com/open-source?utm_source=github&utm_medium=readme&utm_campaign=open-source&utm_content=tags-for-rust-laravel).
If it saves you time, please consider supporting our open-source work — a one-time donation, a
monthly pledge on Patreon or a crypto donation helps fund maintenance, new features and new
packages.

<a href="https://donate.stripe.com/dRmeVe8FX5PF1Qd9pXcEw00"><img src="https://img.shields.io/badge/Donate-Support%20Roundly%20open%20source-F24E29?style=for-the-badge&logo=stripe&logoColor=white" alt="Donate to Roundly open source"></a>
<a href="https://www.patreon.com/cw/roundly"><img src="https://img.shields.io/badge/Patreon-Become%20a%20patron-F96854?style=for-the-badge&logo=patreon&logoColor=white" alt="Become a patron on Patreon"></a>
<a href="https://roundly-consulting.com/support-us?utm_source=github&utm_medium=readme&utm_campaign=open-source&utm_content=tags-for-rust-laravel#crypto"><img src="https://img.shields.io/badge/Crypto-BTC%20%C2%B7%20ETH%20%C2%B7%20BNB%20%C2%B7%20SOL-F7931A?style=for-the-badge&logo=bitcoin&logoColor=white" alt="Donate crypto: BTC, ETH, BNB or SOL"></a>
<!-- roundly-support:end -->

## License

The MIT License (MIT). See [LICENSE.md](LICENSE.md).
