//! The fake: it runs the real writes and records each, so tests assert what happened.

// Its host fixtures are integer-keyed: the `uuid-keys` / `ulid-keys` builds run `string_keys.rs`.
#![cfg(not(any(feature = "uuid-keys", feature = "ulid-keys")))]

mod common;

use std::sync::Arc;

use laravel::testing::prelude::*;
use package_toolkit_for_rust_laravel::reference::ModelRef;
use tags_for_rust_laravel::data::RepairOptions;
use tags_for_rust_laravel::{TagChildren, TagOperation, Taggable, TagsApi, TagsFake, tags};

async fn fake(app: &Application) -> laravel::Result<Arc<TagsFake>> {
    let registry = tags().await?.registry().clone();
    let fake = Arc::new(TagsFake::new(registry));
    app.swap_as(fake.clone() as Arc<dyn TagsApi>);
    Ok(fake)
}

#[laravel::test(app = common::create)]
async fn the_fake_records_tagging(app: Application) -> laravel::Result<()> {
    let fake = fake(&app).await?;
    fake.assert_nothing_happened();
    common::define_types().await?;
    let article = common::article("a").await?;
    let reference = ModelRef::of(&article);
    article.attach_tags(["live", "outdoor"], Some("label")).await?;
    fake.assert_tagged(&reference, Some(&["live"]), Some("label"));
    fake.assert_tagged(&reference, None, None);
    article.detach_tags("live", Some("label")).await?;
    fake.assert_untagged(&reference, Some(&["live"]), Some("label"));
    article.sync_tags(["fresh"], Some("label")).await?;
    fake.assert_synced(&reference, "label");
    article.clear_tags(None).await?;
    fake.assert_cleared(&reference, None);
    assert_eq!(fake.recorded(Some(TagOperation::Attach)).len(), 1);
    assert_eq!(article.all_tags().await?, [] as [tags_for_rust_laravel::Tag; 0]);
    Ok(())
}

#[laravel::test(app = common::create)]
async fn the_fake_records_the_catalog(app: Application) -> laravel::Result<()> {
    let fake = fake(&app).await?;
    let tags = common::define_types().await?;
    fake.assert_no_tag_created();
    let genre = tags.tag_type("genre")?;
    let music = genre.make("Music").create().await?;
    let jazz = genre.make("Jazz").under(Some(&music)).create().await?;
    let rock = genre.make("Rock").create().await?;
    fake.assert_tag_created(Some(&|tag| tag.slug_text().as_deref() == Some("jazz")));
    let rock = genre.rename(&rock, "Hard rock").await?;
    fake.assert_tag_updated(None);
    let rock = genre.move_to(&rock, Some(&music), None).await?;
    fake.assert_tag_moved(None);
    genre
        .reorder(Some(&music), vec![(&rock).into(), (&jazz).into()])
        .await?;
    fake.assert_tags_reordered(Some("genre"));
    let other = genre.make("Other").create().await?;
    let merge = genre.merge(&other, &music, TagChildren::Refuse).await?;
    fake.assert_tag_merged(Some(&|merged| merged.into.id == music.id));
    genre.restore(&merge.from).await?;
    fake.assert_tag_restored(None);
    genre.delete(&rock, TagChildren::Refuse).await?;
    fake.assert_tag_deleted(None);
    tags.repair(RepairOptions::default()).await?;
    fake.assert_repaired(None);
    app.command("tags:repair --dry-run").await.assert_successful();
    fake.assert_repaired(Some(&|report| report.dry_run));
    Ok(())
}

#[laravel::test(app = common::create)]
async fn no_op_writes_are_marked(app: Application) -> laravel::Result<()> {
    let fake = fake(&app).await?;
    let tag = tags().await?.tag_type("tag")?;
    let rock = tag.make("Rock").create().await?;
    tag.move_to(&rock, None, None).await?;
    fake.assert_no_tag_moved();
    fake.assert_nothing_tagged();
    fake.assert_nothing_untagged();
    fake.assert_nothing_synced();
    fake.assert_nothing_cleared();
    fake.assert_no_tag_updated();
    fake.assert_no_tag_deleted();
    fake.assert_no_tag_restored();
    fake.assert_no_tag_merged();
    fake.assert_no_tags_reordered();
    fake.assert_nothing_repaired();
    Ok(())
}

#[laravel::test(app = common::create)]
#[should_panic(expected = "Expected no tag operations")]
async fn a_missing_assertion_fails(app: Application) {
    let fake = fake(&app).await.unwrap();
    tags()
        .await
        .unwrap()
        .tag_type("tag")
        .unwrap()
        .make("Rock")
        .create()
        .await
        .unwrap();
    fake.assert_nothing_happened();
}

#[laravel::test(app = common::create)]
#[should_panic(expected = "Expected")]
async fn an_unmet_tagged_assertion_fails(app: Application) {
    let fake = fake(&app).await.unwrap();
    let article = common::article("a").await.unwrap();
    fake.assert_tagged(&ModelRef::of(&article), None, None);
}
