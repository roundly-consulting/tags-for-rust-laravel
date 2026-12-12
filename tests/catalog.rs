//! The catalog: creating, finding, renaming, slugs, deletes, restores and recreation.

// Its host fixtures are integer-keyed: the `uuid-keys` / `ulid-keys` builds run `string_keys.rs`.
#![cfg(not(any(feature = "uuid-keys", feature = "ulid-keys")))]

mod common;

use laravel::testing::prelude::*;
use package_toolkit_for_rust_laravel::locale;
use tags_for_rust_laravel::data::UpdateTagData;
use tags_for_rust_laravel::{Tag, TagChildren, tags};

async fn count() -> laravel::Result<u64> {
    Tag::query().count().await
}

#[laravel::test(app = common::create)]
async fn a_string_resolves_by_slug_along_the_locale_chain(app: Application) -> laravel::Result<()> {
    let _ = &app;
    let tag = tags().await?.tag_type("tag")?;
    let rock = tag.make([("en", "Rock"), ("sk", "Skala")]).create().await?;
    locale::set("sk");
    assert_eq!(tag.find("skala").await?.map(|found| found.id), Some(rock.id));
    assert_eq!(tag.find("Rock").await?.map(|found| found.id), Some(rock.id));
    assert!(tag.find("nothing").await?.is_none());
    assert_eq!(common::code(tag.find_or_fail("nothing").await), "tag_not_found");
    Ok(())
}

#[laravel::test(app = common::create)]
async fn case_and_punctuation_variants_are_one_tag(app: Application) -> laravel::Result<()> {
    let _ = &app;
    let tag = tags().await?.tag_type("tag")?;
    let rock = tag.find_or_create("Rock").await?;
    for variant in ["rock", "ROCK", "Rock!", "  rock  ", "rock."] {
        assert_eq!(tag.find_or_create(variant).await?.id, rock.id, "{variant}");
    }
    assert_eq!(count().await?, 1);
    Ok(())
}

#[laravel::test(app = common::create)]
async fn find_or_create_with_a_locale_map_matches_one_locale(app: Application) -> laravel::Result<()> {
    let _ = &app;
    let tag = tags().await?.tag_type("tag")?;
    let music = tag.find_or_create([("en", "Music"), ("sk", "Hudba")]).await?;
    let again = tag.find_or_create([("en", "music"), ("sk", "Something else")]).await?;
    assert_eq!(again.id, music.id);
    locale::set("sk");
    let by_sk = tag.find_or_create([("en", "Other"), ("sk", "Hudba")]).await?;
    assert_eq!(by_sk.id, music.id);
    let error = tag.find_or_create([("sk", "Nová"), ("en", "Music")]).await.unwrap_err();
    assert_eq!(error.error_code(), "duplicate_tag");
    assert!(error.to_string().contains("[music] v jazyku [en]"), "{error}");
    Ok(())
}

#[laravel::test(app = common::create)]
async fn the_slug_dictionary_keeps_c_cpp_and_csharp_apart(app: Application) -> laravel::Result<()> {
    let _ = &app;
    let tag = tags().await?.tag_type("tag")?;
    let mut slugs = Vec::new();
    for name in ["C", "C++", "C#"] {
        slugs.push(tag.find_or_create(name).await?.slug_text().unwrap_or_default());
    }
    assert_eq!(slugs, ["c", "c-plus-plus", "c-sharp"]);
    Ok(())
}

#[laravel::test(app = common::create)]
async fn a_taken_slug_is_a_duplicate_never_a_suffix(app: Application) -> laravel::Result<()> {
    let _ = &app;
    let tag = tags().await?.tag_type("tag")?;
    tag.make("Rock").create().await?;
    let error = tag.make("rock!").create().await.unwrap_err();
    assert!(error.to_string().contains("[rock] in [en]"), "{error}");
    let pop = tag.make("Pop").create().await?;
    assert_eq!(common::code(tag.rename(&pop, "ROCK").await), "duplicate_tag");
    assert_eq!(tag.find_or_fail("pop").await?.name_text().as_deref(), Some("Pop"));
    Ok(())
}

#[laravel::test(app = common::create)]
async fn a_rename_onto_a_trashed_slug_points_to_restore(app: Application) -> laravel::Result<()> {
    let _ = &app;
    let tag = tags().await?.tag_type("tag")?;
    let rock = tag.make("Rock").create().await?;
    let pop = tag.make("Pop").create().await?;
    tag.delete(&rock, TagChildren::Refuse).await?;
    let error = tag.rename(&pop, "Rock").await.unwrap_err();
    assert!(error.to_string().contains("restore that tag instead"), "{error}");
    Ok(())
}

#[laravel::test(app = common::create)]
async fn find_or_create_restores_a_deleted_tag(app: Application) -> laravel::Result<()> {
    let _ = &app;
    let tag = tags().await?.tag_type("tag")?;
    let rock = tag.make("Rock").create().await?;
    let deleted = tag.delete(&rock, TagChildren::Refuse).await?;
    assert!(deleted.trashed());
    assert!(tag.find("rock").await?.is_none());
    assert_eq!(tag.find_trashed("rock").await?.map(|found| found.id), Some(rock.id));
    let again = tag.find_or_create("Rock").await?;
    assert_eq!(again.id, rock.id);
    assert!(!again.trashed());
    assert_eq!(count().await?, 1);
    Ok(())
}

#[laravel::test(app = common::create)]
async fn updates_validate_and_keep_untouched_fields(app: Application) -> laravel::Result<()> {
    let _ = &app;
    let tag = tags().await?.tag_type("tag")?;
    let rock = tag
        .make("Rock")
        .description("Loud.")
        .color(Some("#ABCDEF"))
        .icon(Some("guitar"))
        .create()
        .await?;
    assert_eq!(rock.color.as_deref(), Some("#abcdef"));
    let renamed = tag.edit(&rock)?.name("Hard rock").icon(None).save().await?;
    assert_eq!(renamed.slug_text().as_deref(), Some("hard-rock"));
    assert_eq!(renamed.description_text().as_deref(), Some("Loud."));
    assert_eq!(renamed.color.as_deref(), Some("#abcdef"));
    assert_eq!(renamed.icon, None);
    let cleared = tag
        .update(
            &renamed,
            UpdateTagData {
                description: Some(None),
                ..UpdateTagData::default()
            },
        )
        .await?;
    assert_eq!(cleared.description_text(), None);
    assert_eq!(
        common::code(tag.edit(&cleared)?.color(Some("red")).save().await),
        "invalid_tag"
    );
    assert_eq!(common::code(tag.make("!!!").create().await), "invalid_tag");
    assert_eq!(
        common::code(tag.make("Ok").description("<b>bold</b>").create().await),
        "invalid_tag"
    );
    Ok(())
}

#[laravel::test(app = common::create)]
async fn manual_slugs_are_checked_and_kept(app: Application) -> laravel::Result<()> {
    let _ = &app;
    let tags = common::define_types().await?;
    assert_eq!(
        common::code(tags.tag_type("label")?.make("Pop").slug("pop").create().await),
        "invalid_tag"
    );
    let tag = tags.tag_type("genre")?;
    let rock = tag.make("Rock and roll").slug("rnr").create().await?;
    assert_eq!(rock.slug_text().as_deref(), Some("rnr"));
    assert_eq!(
        common::code(tag.make("Pop").slug("Not A Slug").create().await),
        "invalid_tag"
    );
    assert_eq!(tag.find("rnr").await?.map(|found| found.id), Some(rock.id));
    Ok(())
}

#[laravel::test(app = common::create)]
async fn scoped_tags_live_beside_global_ones(app: Application) -> laravel::Result<()> {
    let _ = &app;
    let acme = common::team("Acme").await?;
    let other = common::team("Other").await?;
    let tag = tags().await?.tag_type("tag")?;
    let global = tag.make("Rock").create().await?;
    let acme_tags = tag.within(Some(&common::team_ref(&acme)), true);
    let local = acme_tags.make("Rock").create().await?;
    assert_ne!(local.id, global.id);
    assert_eq!(local.scope(), Some(common::team_ref(&acme)));
    assert_eq!(acme_tags.find("rock").await?.map(|found| found.id), Some(local.id));
    let only_global = tag.within(Some(&common::team_ref(&other)), true);
    assert_eq!(only_global.find("rock").await?.map(|found| found.id), Some(global.id));
    assert_eq!(acme_tags.all().await?.len(), 2);
    assert_eq!(common::code(only_global.ensure_writable(&local)), "tag_not_found");
    Ok(())
}

#[laravel::test(app = common::create)]
async fn keys_and_lists_resolve(app: Application) -> laravel::Result<()> {
    let _ = &app;
    let tags = tags().await?;
    let tag = tags.tag_type("tag")?;
    let rock = tag.make("Rock").create().await?;
    let pop = tag.make("Pop").create().await?;
    assert_eq!(tags.find(&rock.key_text()).await?.map(|found| found.id), Some(rock.id));
    assert_eq!(common::code(tags.find_or_fail("999999").await), "tag_not_found");
    let found = tag.find_many([pop.id, rock.id]).await?;
    assert_eq!(found.len(), 2);
    assert_eq!(common::names(&tag.all().await?), ["Rock", "Pop"]);
    assert_eq!(common::names(&tag.roots().await?), ["Rock", "Pop"]);
    assert_eq!(tags.keys([1, 2]).len(), 2);
    assert_eq!(tag.query()?.count().await?, 2);
    Ok(())
}
