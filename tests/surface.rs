//! The model, factories, enums, data builders and handle reads that hosts call directly.

// Its host fixtures are integer-keyed: the `uuid-keys` / `ulid-keys` builds run `string_keys.rs`.
#![cfg(not(any(feature = "uuid-keys", feature = "ulid-keys")))]

mod common;

use enums_for_rust_laravel::Helpers;
use laravel::testing::prelude::*;
use package_toolkit_for_rust_laravel::reference::ModelRef;
use tags_for_rust_laravel::data::{Localized, RepairOptions, TagData, TagInput, TagSelection, UpdateTagData};
use tags_for_rust_laravel::{FindingSeverity, Tag, TagChildren, TagKey, TagLock, TagOperation, Taggable, TypeSource};
use translatable_for_rust_laravel::Translations;

#[test]
fn enums_keep_the_php_values() {
    for case in TagChildren::ALL {
        assert_eq!(TagChildren::from_value(case.as_str()), Some(case));
        assert_eq!(case.to_string(), case.as_str());
    }
    assert_eq!(TagChildren::default(), TagChildren::Refuse);
    assert_eq!(TagChildren::from_value("nope"), None);
    for case in TagOperation::ALL {
        assert_eq!(TagOperation::from_value(case.as_str()), Some(case));
        assert_eq!(case.to_string(), case.as_str());
    }
    for case in TypeSource::ALL {
        assert_eq!(TypeSource::from_value(case.as_str()), Some(case));
        assert_eq!(case.to_string(), case.as_str());
    }
    for case in FindingSeverity::ALL {
        assert_eq!(FindingSeverity::from_value(case.as_str()), Some(case));
        assert_eq!(case.to_string(), case.as_str());
    }
    assert_eq!(TagOperation::from_value("merge_tag"), Some(TagOperation::MergeTag));
}

// Labels need the application's translator, not I/O.
#[allow(clippy::unused_async)]
#[laravel::test(app = common::create)]
async fn enum_labels_are_translated(app: Application) -> laravel::Result<()> {
    let _ = &app;
    assert_eq!(TagChildren::Reparent.label(), "Move the children to its parent");
    assert_eq!(TypeSource::Config.label(), "Configuration");
    assert_eq!(FindingSeverity::Warning.label(), "Warning");
    assert_eq!(TagOperation::Repair.label(), "Repair tags");
    package_toolkit_for_rust_laravel::locale::set("sk");
    assert_ne!(TagChildren::Reparent.label(), "Move the children to its parent");
    Ok(())
}

#[laravel::test(app = common::create)]
async fn factories_build_valid_rows(app: Application) -> laravel::Result<()> {
    let _ = &app;
    common::define_types().await?;
    let team = common::team("Acme").await?;
    let plain = Tag::factory().create().await?;
    assert_eq!(
        (plain.tag_type.as_str(), plain.depth, plain.is_root()),
        ("tag", 1, true)
    );
    let music = Tag::factory().of_type("genre").named("Music").create().await?;
    let jazz = Tag::factory()
        .under(&music)
        .named_map(Translations::from_pairs([("en", "Jazz")])?)
        .create()
        .await?;
    assert_eq!(jazz.parent_text(), Some(music.key_text()));
    assert_eq!(jazz.ancestor_keys(), [music.key_text()]);
    assert_eq!(jazz.depth, 2);
    let scoped = Tag::factory().within(Some(&common::team_ref(&team)))?.create().await?;
    assert_eq!(scoped.scope(), Some(ModelRef::new("Team", team.id)));
    let global = Tag::factory().within(None)?.create().await?;
    assert_eq!(global.scope(), None);
    let gone = Tag::factory().trashed().create().await?;
    assert!(gone.trashed());
    let lock: TagLock = TagLock::factory().create().await?;
    assert_eq!((lock.tag_type.as_str(), lock.scope_key.as_str()), ("tag", ""));
    assert_eq!(Tag::query().filter(Tag::only_trashed()).count().await?, 1);
    assert_eq!(Tag::query().filter(Tag::live()).count().await?, 5);
    Ok(())
}

#[laravel::test(app = common::create)]
async fn the_model_reads_its_tree_and_texts(app: Application) -> laravel::Result<()> {
    let _ = &app;
    let tags = common::define_types().await?;
    let genre = tags.tag_type("genre")?;
    let music = genre
        .make([("en", "Music"), ("sk", "Hudba")])
        .description([("en", "Sounds"), ("sk", "Zvuky")])
        .create()
        .await?;
    let jazz = genre.make("Jazz").under(Some(&music)).create().await?;
    let rock = genre.make("Rock").under(Some(&music)).create().await?;
    let bebop = genre.make("Bebop").under(Some(&jazz)).create().await?;
    assert_eq!(music.slug_for("sk"), Some("hudba"));
    assert_eq!(music.slugs().get("en"), Some("music"));
    assert_eq!(music.descriptions().get("sk"), Some("Zvuky"));
    assert_eq!(music.description_text().as_deref(), Some("Sounds"));
    assert_eq!(music.slug_text().as_deref(), Some("music"));
    assert_eq!(bebop.definition().await?.name, "genre");
    assert_eq!(bebop.parent().await?.map(|tag| tag.id), Some(jazz.id));
    assert!(music.parent().await?.is_none());
    assert_eq!(common::names(&music.children().await?), ["Jazz", "Rock"]);
    assert_eq!(common::names(&bebop.ancestors().await?), ["Music", "Jazz"]);
    assert_eq!(common::names(&music.descendants().await?), ["Jazz", "Rock", "Bebop"]);
    assert_eq!(common::names(&jazz.siblings().await?), ["Rock"]);
    assert_eq!(rock.taggings().await?.len(), 0);
    let article = common::article("a").await?;
    article.attach_tags(&rock, Some("genre")).await?;
    let taggings = rock.taggings().await?;
    assert_eq!(taggings.len(), 1);
    assert_eq!(taggings[0].taggable_id, article.id);
    Ok(())
}

#[test]
fn data_builders_carry_every_field() {
    let data = TagData::new("Jazz")
        .description("Swing")
        .slug("jazz-music")
        .color("#ffffff")
        .icon("music")
        .position(3)
        .under(None);
    assert_eq!(data.color.as_deref(), Some("#ffffff"));
    assert_eq!(data.icon.as_deref(), Some("music"));
    assert_eq!(data.position, Some(3));
    assert!(data.slug.is_some() && data.description.is_some());
    let update = UpdateTagData::new()
        .name([("en", "Jazz")])
        .description(None)
        .slug("jazz")
        .color(Some("#000000".to_owned()))
        .icon(None);
    assert!(update.name.is_some());
    assert_eq!(update.color, Some(Some("#000000".to_owned())));
    assert!(Localized::map(Vec::<(String, String)>::new()).is_empty_map());
    assert!(!Localized::from("x").is_empty_map());
    assert_eq!(
        Localized::from_json(&serde_json::json!({"en": "A"})),
        Some(Localized::map([("en", "A")]))
    );
    assert_eq!(
        Localized::from_json(&serde_json::json!("A")),
        Some(Localized::from("A"))
    );
    assert_eq!(Localized::from_json(&serde_json::json!(5)), None);
    assert_eq!(
        Localized::from(vec![("en".to_owned(), "A".to_owned())]),
        Localized::map([("en", "A")])
    );
    assert_eq!(Localized::from(&"A".to_owned()), Localized::from("A".to_owned()));
    assert!(TagSelection::of(Vec::<TagInput>::new()).is_empty());
    assert!(!TagSelection::from("a").is_empty());
    assert!(!TagSelection::from(String::from("a")).is_empty());
    assert!(!TagSelection::from(TagKey::of(5)).is_empty());
    assert!(!TagSelection::from(TagInput::from(5_i64)).is_empty());
    assert!(!TagSelection::from(vec!["a", "b"]).is_empty());
    assert!(!TagSelection::from(["a"]).is_empty());
    assert_eq!(TagInput::from(&"x".to_owned()), TagInput::from("x"));
    assert_eq!(TagInput::from(TagKey::of(7)), TagInput::from(7_i64));
    let options = RepairOptions::default();
    assert!(options.paths && options.scope_keys && options.counts && options.orphans && !options.dry_run);
}

#[laravel::test(app = common::create)]
async fn handles_find_and_edit(app: Application) -> laravel::Result<()> {
    let _ = &app;
    let tags = common::define_types().await?;
    assert!(format!("{tags:?}").contains("Tags"));
    assert_eq!(tags.types()?.len(), 3);
    assert_eq!(tags.keys([1, 2]), [TagKey::of(1), TagKey::of(2)]);
    let label = tags.tag_type("label")?;
    assert!(format!("{label:?}").contains("label"));
    assert_eq!(label.definition().name, "label");
    let live = label.create(TagData::new("Live")).await?;
    let found = label.find_or_create("Live").await?;
    assert_eq!(found.id, live.id);
    let built = label
        .make("Outdoor")
        .color(Some("#00ff00"))
        .icon(Some("sun"))
        .position(Some(0));
    assert_eq!(built.data().color.as_deref(), Some("#00ff00"));
    let outdoor = built.find_or_create().await?;
    assert_eq!(outdoor.icon.as_deref(), Some("sun"));
    let edited = label
        .edit(&outdoor)?
        .name("Open air")
        .description(Some(Localized::from("Under the sky")))
        .color(None)
        .icon(Some("cloud"))
        .save()
        .await?;
    assert_eq!(edited.slug_text().as_deref(), Some("open-air"));
    let genre = tags.tag_type("genre")?;
    let swing = genre.make("Swing").slug("swing-era").create().await?;
    let swing = genre.edit(&swing)?.slug("swing-time").save().await?;
    assert_eq!(swing.slug_text().as_deref(), Some("swing-time"));
    assert_eq!(edited.color, None);
    let updated = label.update(&edited, UpdateTagData::new().icon(None)).await?;
    assert_eq!(updated.icon, None);
    assert_eq!(tags.find(&live.key_text()).await?.map(|tag| tag.id), Some(live.id));
    assert_eq!(tags.find_or_fail(&live.key_text()).await?.id, live.id);
    assert_eq!(common::code(tags.find_or_fail("999999").await), "tag_not_found");
    assert_eq!(common::code(label.find_or_fail("nope").await), "tag_not_found");
    assert_eq!(label.find_many([live.id, outdoor.id]).await?.len(), 2);
    assert_eq!(label.all().await?.len(), 2);
    assert_eq!(label.roots().await?.len(), 2);
    assert_eq!(label.tree(None).await?.len(), 2);
    assert!(label.query()?.count().await? >= 2);
    assert_eq!(label.write_scope_key()?, "");
    label.delete(&live, TagChildren::Refuse).await?;
    assert_eq!(label.find_trashed("live").await?.map(|tag| tag.id), Some(live.id));
    assert!(label.find("live").await?.is_none());
    let loaded = tags.load_ancestors(std::slice::from_ref(&outdoor)).await?;
    assert_eq!(loaded, [Vec::<Tag>::new()]);
    Ok(())
}

#[laravel::test(app = common::create)]
async fn taggable_handles_read_and_write(app: Application) -> laravel::Result<()> {
    let _ = &app;
    let tags = common::define_types().await?;
    let article = common::article("a").await?;
    let handle = tags.for_model(&article)?;
    assert!(format!("{handle:?}").contains("Article"));
    assert_eq!(handle.model().id, article.id);
    let same = tags.for_taggable(handle.model().clone());
    let changes = tags.attach(&article, ["Live", "Outdoor"], Some("label")).await?;
    assert_eq!(changes.attached.len(), 2);
    assert!(!changes.is_empty());
    assert_eq!(changes.of_type("genre").attached.len(), 0);
    assert!(same.has("live", Some("label")).await?);
    assert!(article.has_tag("outdoor", Some("label")).await?);
    assert!(article.has_any_tags(["nope", "live"], Some("label")).await?);
    assert!(!article.has_all_tags(["nope", "live"], Some("label")).await?);
    assert!(handle.has_all(["live", "outdoor"], Some("label")).await?);
    assert_eq!(
        handle
            .find_many(changes.attached.iter().map(|tag| tag.id), "label")
            .await?
            .len(),
        2
    );
    assert_eq!(handle.of("label").await?.len(), 2);
    assert!(handle.one("genre").await?.is_none());
    tags.detach(&article, "live", Some("label")).await?;
    tags.sync(&article, ["Fresh"], Some("label")).await?;
    assert_eq!(common::names(&handle.all().await?), ["Fresh"]);
    tags.clear(&article, Some("label")).await?;
    assert_eq!(handle.all().await?.len(), 0);
    handle.attach("Again", Some("label")).await?;
    handle.detach("again", Some("label")).await?;
    handle.sync(["One"], Some("label")).await?;
    handle.clear(None).await?;
    tags.attach(&article, "Kept", Some("label")).await?;
    let cleared = tags.clear_deleted(&article).await?;
    assert_eq!(cleared.detached.len(), 1);
    let report = tags
        .repair(RepairOptions {
            dry_run: true,
            ..RepairOptions::default()
        })
        .await?;
    assert!(report.is_clean(), "{report:?}");
    Ok(())
}
