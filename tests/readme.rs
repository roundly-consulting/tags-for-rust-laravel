//! The README's usage example, run as written.

// Its host fixtures are integer-keyed: the `uuid-keys` / `ulid-keys` builds run `string_keys.rs`.
#![cfg(not(any(feature = "uuid-keys", feature = "ulid-keys")))]

mod common;

use laravel::model::{create, model};
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use tags_for_rust_laravel::{HostColumns, SoftDeletable, TagFilter, Taggable, scopes, tags};

#[model(table = "concerts", morph = "Concert")]
struct Concert {
    id: i64,
    #[default]
    title: String,
    created_at: Option<Timestamp>,
    updated_at: Option<Timestamp>,
}

impl Taggable for Concert {}
impl SoftDeletable for Concert {} // never soft-deleted; else DELETED_AT = Some("deleted_at")

fn create() -> Application {
    common::configure_with(common::provider().taggable::<Concert>("concert"), &[]).create()
}

#[laravel::test(app = create)]
async fn the_readme_example_works(app: Application) -> laravel::Result<()> {
    let _ = &app;
    let concert = create!(Concert {
        title: "Live at the Lake"
    })
    .await?;
    let other = create!(Concert { title: "Unplugged" }).await?;

    let tags = tags().await?;

    // Declare your tag types once, at boot
    tags.define("genre", |rules| rules.hierarchical(None).single())?; // a curated category tree, one per model
    tags.define("label", |rules| rules.max(Some(5)).free_form())?; // free-form labels, up to five

    // Build the tree (names are translatable; a plain string is the current locale)
    let genre = tags.tag_type("genre")?;
    let music = genre
        .make([("en", "Music"), ("sk", "Hudba")])
        .color(Some("#f24e29"))
        .create()
        .await?;
    let jazz = genre.make("Jazz").under(Some(&music)).create().await?;

    // Tag any Taggable model
    concert.sync_tags(&jazz, Some("genre")).await?;
    concert.attach_tags(["Live", "Outdoor"], Some("label")).await?; // unknown labels are created on the fly

    // Query: "music" also matches everything under it
    let under_music = TagFilter::new(["music"]).of_type("genre").with_descendants();
    let condition = scopes::any(&HostColumns::of::<Concert>(), &under_music).await?;
    let concerts = Concert::query().filter(condition).get().await?;
    assert_eq!(
        concerts.iter().map(|found| found.id).collect::<Vec<_>>(),
        vec![concert.id]
    );
    assert_ne!(concert.id, other.id);

    // Read
    let genre_of = concert.tag_of("genre").await?; // Jazz
    let labels = concert.tags_of("label").await?; // Live, Outdoor
    assert_eq!(genre_of.and_then(|tag| tag.name_text()).as_deref(), Some("Jazz"));
    assert_eq!(
        labels
            .iter()
            .filter_map(tags_for_rust_laravel::Tag::name_text)
            .collect::<Vec<_>>(),
        ["Live", "Outdoor"]
    );

    // Autocomplete and popularity
    let suggestions = tags.tag_type("label")?.suggest("liv", None).await?; // prefix matches first, in every locale
    let popular = tags.tag_type("label")?.popular(Some(10), None).await?;
    assert_eq!(suggestions.len(), 1);
    assert_eq!(popular.len(), 2);
    assert_eq!(music.slug_for("sk"), Some("hudba"));
    Ok(())
}
