//! Merges: taggings move and deduplicate, children follow the mode, refused merges change nothing.

// Its host fixtures are integer-keyed: the `uuid-keys` / `ulid-keys` builds run `string_keys.rs`.
#![cfg(not(any(feature = "uuid-keys", feature = "ulid-keys")))]

mod common;

use common::{Article, Note, ScopedArticle};
use laravel::db::{self, col, values};
use laravel::event;
use laravel::model::create;
use laravel::testing::prelude::*;
use tags_for_rust_laravel::events::TagMerged;
use tags_for_rust_laravel::{Tag, TagChildren, Taggable, Tagging, TypeTags, tags};

async fn snapshot() -> laravel::Result<(Vec<Tag>, Vec<Tagging>)> {
    let tags = Tag::query().order_by(Tag::id).get().await?;
    let taggings: Vec<Tagging> = db::table("taggables")
        .order_by("tag_id")
        .order_by("taggable_type")
        .order_by("taggable_id")
        .get()
        .await?;
    Ok((tags, taggings))
}

async fn tagged_with(tag: &Tag) -> laravel::Result<Vec<String>> {
    let rows: Vec<Tagging> = db::table("taggables")
        .filter(col("tag_id").eq(tag.id))
        .order_by("taggable_type")
        .order_by("taggable_id")
        .get()
        .await?;
    Ok(rows
        .iter()
        .map(|row| format!("{}:{}", row.taggable_type, row.taggable_id))
        .collect())
}

async fn plain() -> laravel::Result<TypeTags> {
    Ok(tags().await?.tag_type("tag")?)
}

#[laravel::test(app = common::create)]
async fn taggings_move_across_models_and_owners(app: Application) -> laravel::Result<()> {
    let tags = plain().await?;
    let acme = common::team("Acme").await?;
    let globex = common::team("Globex").await?;
    let from = tags.make("Rock").create().await?;
    let into = tags.make("Rock music").create().await?;
    app.travel_to(
        "2026-01-01T10:00:00Z"
            .parse::<laravel::time::Timestamp>()
            .unwrap_or_default(),
    );
    let article = create!(Article { title: "a" }).await?;
    article.attach_tags(&from, None).await?;
    let note = create!(Note { body: "n" }).await?;
    note.attach_tags(&from, None).await?;
    let acme_ticket = common::scoped_article("t", Some(&acme)).await?;
    acme_ticket.attach_tags(&from, None).await?;
    let both: ScopedArticle = common::scoped_article("b", Some(&globex)).await?;
    both.attach_tags(vec![from.clone(), into.clone()], None).await?;
    common::article("only into").await?.attach_tags(&into, None).await?;

    let merge = tags.merge(&from, &into, TagChildren::Refuse).await?;
    assert_eq!((merge.moved, merge.deduplicated), (3, 1));
    assert_eq!((merge.into.id, merge.into.usage_count), (into.id, 5));
    assert!(merge.from.trashed());
    assert_eq!(merge.from.usage_count, 0);
    assert_eq!(tagged_with(&from).await?, [] as [std::string::String; 0]);
    assert_eq!(tagged_with(&into).await?.len(), 5);
    for keys in [
        article.tags_of("tag").await?,
        note.tags_of("tag").await?,
        acme_ticket.tags_of("tag").await?,
        both.tags_of("tag").await?,
    ] {
        assert_eq!(keys.iter().map(|tag| tag.id).collect::<Vec<_>>(), [into.id]);
    }
    // The rows moved, never re-inserted: their own columns stay.
    let row: Option<Tagging> = db::table("taggables")
        .filter(col("taggable_type").eq("Note"))
        .first()
        .await?;
    assert_eq!(
        row.and_then(|row| row.created_at).map(|at| at.to_string()).as_deref(),
        Some("2026-01-01T10:00:00Z")
    );
    Ok(())
}

#[laravel::test(app = common::create)]
async fn a_tagging_of_an_unknown_model_moves_and_counts_recompute(app: Application) -> laravel::Result<()> {
    let _ = &app;
    let tags = plain().await?;
    let from = tags.make("Rock").create().await?;
    let into = tags.make("Pop").create().await?;
    db::table("taggables")
        .insert(values! { tag_id: from.id, taggable_type: "gone_model", taggable_id: 7_i64, type: "tag" })
        .await?;
    common::article("a").await?.attach_tags(&from, None).await?;
    common::article("b")
        .await?
        .attach_tags(vec![from.clone(), into.clone()], None)
        .await?;
    db::table("tags")
        .filter(col("id").eq(into.id))
        .update(values! { usage_count: 40_i64 })
        .await?;
    let merge = tags.merge(&from, &into, TagChildren::Refuse).await?;
    assert_eq!((merge.moved, merge.deduplicated, merge.into.usage_count), (2, 1, 3));
    assert!(tagged_with(&into).await?.contains(&"gone_model:7".to_owned()));
    let unused = tags.make("Unused").create().await?;
    let merge = tags.merge(&unused, &into, TagChildren::Refuse).await?;
    assert_eq!((merge.moved, merge.deduplicated), (0, 0));
    Ok(())
}

#[laravel::test(app = common::create)]
async fn a_scoped_handle_merges_into_a_global_tag(app: Application) -> laravel::Result<()> {
    let _ = &app;
    let tags = plain().await?;
    let acme = common::team("Acme").await?;
    let acme_tags = tags.within(Some(&common::team_ref(&acme)), true);
    let from = acme_tags.make("Printer").create().await?;
    let into = tags.make("Printers").create().await?;
    let ticket = common::scoped_article("t", Some(&acme)).await?;
    ticket.attach_tags(&from, None).await?;
    assert_eq!(acme_tags.merge(&from, &into, TagChildren::Refuse).await?.moved, 1);
    assert_eq!(
        ticket
            .tags_of("tag")
            .await?
            .iter()
            .map(|tag| tag.id)
            .collect::<Vec<_>>(),
        [into.id]
    );
    Ok(())
}

#[laravel::test(app = common::create)]
async fn children_are_refused_reparented_or_deleted(app: Application) -> laravel::Result<()> {
    let _ = &app;
    let handle = tags().await?;
    handle.define("genre", |rules| rules.hierarchical(None))?;
    let genres = handle.tag_type("genre")?;
    let music = genres.make("Music").create().await?;
    let rock = genres.make("Rock").under(Some(&music)).create().await?;
    let from = genres.make("Jazz").create().await?;
    let bebop = genres.make("Bebop").under(Some(&from)).create().await?;
    let cool = genres.make("Cool").under(Some(&bebop)).create().await?;
    let swing = genres.make("Swing").under(Some(&from)).create().await?;

    let before = snapshot().await?;
    let error = genres.merge(&from, &music, TagChildren::Refuse).await.unwrap_err();
    assert_eq!(
        error.to_string(),
        "The tag [jazz] has children: move them to the tag it merges into, or delete them with it."
    );
    assert_eq!(snapshot().await?, before);

    let article = common::article("a").await?;
    article
        .attach_tags(vec![from.clone(), bebop.clone()], Some("genre"))
        .await?;
    let events = event::fake().only::<TagMerged>();
    let merge = genres.merge(&from, &music, TagChildren::Reparent).await?;
    events.assert_dispatched_times::<TagMerged>(1);
    let prefix = format!("/{}/", music.id);
    assert_eq!(merge.moved, 1);
    assert_eq!(common::slugs(&music.children().await?), ["rock", "bebop", "swing"]);
    assert_eq!(common::fresh(&rock).await?.position, 0);
    let bebop = common::fresh(&bebop).await?;
    assert_eq!(
        (bebop.path.clone(), bebop.depth, bebop.position),
        (prefix.clone(), 2, 1)
    );
    assert_eq!(common::fresh(&swing).await?.position, 2);
    assert_eq!(common::fresh(&cool).await?.path, format!("{prefix}{}/", bebop.id));

    let punk = genres.make("Punk").under(Some(&rock)).create().await?;
    let error = genres.merge(&music, &punk, TagChildren::Reparent).await.unwrap_err();
    assert_eq!(
        error.to_string(),
        "A tag cannot be merged into one of its own descendants."
    );
    let other = genres.make("Other").create().await?;
    let merge = genres.merge(&rock, &other, TagChildren::Delete).await?;
    assert!(common::fresh(&punk).await?.trashed());
    assert!(merge.from.trashed());
    Ok(())
}

#[laravel::test(app = common::create)]
async fn refused_merges_change_nothing(app: Application) -> laravel::Result<()> {
    let _ = &app;
    let handle = tags().await?;
    handle.define("label", |rules| rules)?;
    let tags = plain().await?;
    let acme = common::team("Acme").await?;
    let globex = common::team("Globex").await?;
    common::article("a").await?.attach_tags(["Rock", "Pop"], None).await?;
    let rock = tags.find_or_fail("rock").await?;
    let pop = tags.find_or_fail("pop").await?;
    let other_type = handle.tag_type("label")?.make("Rock").create().await?;
    let acme_tags = tags.within(Some(&common::team_ref(&acme)), true);
    let fax = acme_tags.make("Fax").create().await?;
    let faxes = tags
        .within(Some(&common::team_ref(&globex)), true)
        .make("Faxes")
        .create()
        .await?;
    let jazz = tags.make("Jazz").create().await?;
    let jazz = tags.delete(&jazz, TagChildren::Refuse).await?;

    let before = snapshot().await?;
    let cases = [
        (
            tags.merge(&rock, &rock, TagChildren::Refuse).await,
            "A tag cannot be merged into itself.",
        ),
        (
            tags.merge(&other_type, &pop, TagChildren::Refuse).await,
            "Expected a tag of type [tag], got one of type [label].",
        ),
        (
            tags.merge(&rock, &other_type, TagChildren::Refuse).await,
            "Expected a tag of type [tag], got one of type [label].",
        ),
        (
            acme_tags.merge(&fax, &faxes, TagChildren::Refuse).await,
            "The tag [faxes] belongs to a scope this handle does not read.",
        ),
        (
            tags.within(Some(&common::team_ref(&acme)), false)
                .merge(&fax, &pop, TagChildren::Refuse)
                .await,
            "The tag [pop] belongs to a scope this handle does not read.",
        ),
        (
            acme_tags.merge(&rock, &fax, TagChildren::Refuse).await,
            "The tag [rock] belongs to another scope than this handle writes to.",
        ),
        (
            tags.merge(&fax, &pop, TagChildren::Refuse).await,
            "The tag [fax] belongs to another scope than this handle writes to.",
        ),
        (
            tags.merge(&jazz, &pop, TagChildren::Refuse).await,
            "The tag is deleted.",
        ),
        (
            tags.merge(&rock, &jazz, TagChildren::Refuse).await,
            "The tag is deleted.",
        ),
    ];
    for (result, message) in cases {
        assert_eq!(result.map(|merge| merge.into.id).unwrap_err().to_string(), message);
    }
    assert_eq!(snapshot().await?, before);
    Ok(())
}

#[laravel::test(app = common::create)]
async fn a_merged_tag_stays_merged(app: Application) -> laravel::Result<()> {
    let _ = &app;
    let tags = plain().await?;
    let from = tags.make("Rock").create().await?;
    let into = tags.make("Pop").create().await?;
    let article = common::article("a").await?;
    article.attach_tags(&from, None).await?;
    let merge = tags.merge(&from, &into, TagChildren::Refuse).await?;
    let restored = tags.restore(&merge.from).await?;
    assert_eq!(restored.usage_count, 0);
    assert_eq!(tagged_with(&restored).await?, [] as [std::string::String; 0]);
    let deleted = tags.delete(&restored, TagChildren::Refuse).await?;
    assert_eq!(common::code(article.attach_tags(&deleted, None).await), "tag_not_found");
    Ok(())
}

/// Two merges into each other at once: one wins, the other finds its tag deleted; no tagging is
/// lost and every count matches its rows. PostgreSQL only: SQLite serialises writers anyway.
#[laravel::test(app = common::create)]
async fn concurrent_merges_lose_nothing(app: Application) -> laravel::Result<()> {
    let _ = &app;
    if laravel::db::default_connection()?.driver() == laravel::db::Driver::Sqlite {
        return Ok(());
    }
    let tags = plain().await?;
    let a = tags.make("Alpha").create().await?;
    let b = tags.make("Beta").create().await?;
    for index in 0..10 {
        let article = common::article(&format!("a{index}")).await?;
        let pick = if index % 3 == 0 {
            vec![a.clone(), b.clone()]
        } else if index % 2 == 0 {
            vec![a.clone()]
        } else {
            vec![b.clone()]
        };
        article.attach_tags(pick, None).await?;
    }
    let (first, second) = tokio::join!(
        tags.merge(&a, &b, TagChildren::Refuse),
        tags.merge(&b, &a, TagChildren::Refuse)
    );
    assert!(first.is_ok() ^ second.is_ok(), "{first:?} {second:?}");
    let survivor = if first.is_ok() { &b } else { &a };
    assert_eq!(tagged_with(survivor).await?.len(), 10);
    assert_eq!(common::fresh(survivor).await?.usage_count, 10);
    Ok(())
}

/// `count` taggings of `tag` on notes `first..first + count` (the notes need not exist).
async fn bulk_tag(tag: &Tag, first: i64, count: i64) -> laravel::Result<()> {
    let mut rows = Vec::new();
    for id in first..first + count {
        rows.push(values! { tag_id: tag.id, taggable_type: "Note", taggable_id: id, type: "tag" });
        if rows.len() == 500 {
            db::table("taggables").insert(std::mem::take(&mut rows)).await?;
        }
    }
    if !rows.is_empty() {
        db::table("taggables").insert(rows).await?;
    }
    Ok(())
}

#[laravel::test(app = common::create)]
async fn merging_popular_tags_stays_linear(app: Application) -> laravel::Result<()> {
    let _ = &app;
    let tag = plain().await?;
    let from = tag.make("From").create().await?;
    let into = tag.make("Into").create().await?;
    bulk_tag(&from, 1, 25_000).await?;
    bulk_tag(&into, 20_001, 25_000).await?;
    let started = std::time::Instant::now();
    tag.merge(&from, &into, TagChildren::Refuse).await?;
    let took = started.elapsed();
    assert!(took < std::time::Duration::from_secs(8), "the merge took {took:?}");
    assert_eq!(
        db::table("taggables").filter(col("tag_id").eq(into.id)).count().await?,
        45_000
    );
    Ok(())
}
