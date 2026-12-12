//! Trees: paths, depth caps, moves, reorders, deletes and restores.

// Its host fixtures are integer-keyed: the `uuid-keys` / `ulid-keys` builds run `string_keys.rs`.
#![cfg(not(any(feature = "uuid-keys", feature = "ulid-keys")))]

mod common;

use laravel::db::col;
use laravel::event;
use laravel::model::create;
use laravel::testing::prelude::*;
use tags_for_rust_laravel::events::{TagMoved, TagsReordered};
use tags_for_rust_laravel::{Tag, TagChildren, Taggable, TypeTags, tags};

struct Tree {
    genres: TypeTags,
    music: Tag,
    jazz: Tag,
    bebop: Tag,
}

async fn tree() -> laravel::Result<Tree> {
    let tags = tags().await?;
    tags.define("genre", |rules| rules.hierarchical(Some(4)).single())?;
    let genres = tags.tag_type("genre")?;
    let music = genres.make("Music").create().await?;
    let jazz = genres.make("Jazz").under(Some(&music)).create().await?;
    let bebop = genres.make("Bebop").under(Some(&jazz)).create().await?;
    Ok(Tree {
        genres,
        music,
        jazz,
        bebop,
    })
}

#[laravel::test(app = common::create)]
async fn paths_and_depths_follow_parents(app: Application) -> laravel::Result<()> {
    let _ = &app;
    let tree = tree().await?;
    assert_eq!((tree.music.path.as_str(), tree.music.depth), ("/", 1));
    assert_eq!(tree.jazz.path, format!("/{}/", tree.music.id));
    assert_eq!(
        (tree.bebop.path.clone(), tree.bebop.depth),
        (format!("/{}/{}/", tree.music.id, tree.jazz.id), 3)
    );
    assert_eq!(common::names(&tree.bebop.ancestors().await?), ["Music", "Jazz"]);
    assert_eq!(common::names(&tree.music.descendants().await?), ["Jazz", "Bebop"]);
    assert_eq!(tree.jazz.parent().await?.map(|parent| parent.id), Some(tree.music.id));
    assert!(tree.music.is_root());
    let loaded = tags()
        .await?
        .load_ancestors(&[tree.bebop.clone(), tree.music.clone()])
        .await?;
    assert_eq!(loaded.iter().map(std::vec::Vec::len).collect::<Vec<_>>(), [2, 0]);
    Ok(())
}

#[laravel::test(app = common::create)]
async fn children_share_type_and_scope(app: Application) -> laravel::Result<()> {
    let _ = &app;
    let tree = tree().await?;
    let tags = tags().await?;
    tags.define("other", |rules| rules.hierarchical(None))?;
    let foreign = tags.tag_type("other")?.make("Foreign").create().await?;
    assert_eq!(
        common::code(tree.genres.make("X").under(Some(&foreign)).create().await),
        "tag_type_mismatch"
    );
    let team = common::team("Acme").await?;
    let scoped = tree.genres.within(Some(&common::team_ref(&team)), true);
    assert_eq!(
        common::code(scoped.make("X").under(Some(&tree.music)).create().await),
        "tag_not_found"
    );
    tree.genres.delete(&tree.bebop, TagChildren::Refuse).await?;
    let error = tree
        .genres
        .make("Y")
        .under(Some(&common::fresh(&tree.bebop).await?))
        .create()
        .await
        .unwrap_err();
    assert!(error.to_string().contains("parent tag is deleted"), "{error}");
    Ok(())
}

#[laravel::test(app = common::create)]
async fn flat_types_refuse_parents(app: Application) -> laravel::Result<()> {
    let _ = &app;
    let tag = tags().await?.tag_type("tag")?;
    let live = tag.make("Live").create().await?;
    let error = tag.make("Child").under(Some(&live)).create().await.unwrap_err();
    assert!(error.to_string().contains("flat"), "{error}");
    assert_eq!(
        common::code(tag.move_to(&live, Some(&live), None).await),
        "invalid_hierarchy"
    );
    Ok(())
}

#[laravel::test(app = common::create)]
async fn depth_is_capped(app: Application) -> laravel::Result<()> {
    let _ = &app;
    let tree = tree().await?;
    let cool = tree.genres.make("Cool").under(Some(&tree.bebop)).create().await?;
    assert_eq!(cool.depth, 4);
    let error = tree
        .genres
        .make("Too deep")
        .under(Some(&cool))
        .create()
        .await
        .unwrap_err();
    assert!(error.to_string().contains("at most 4 levels"), "{error}");
    let rock = tree.genres.make("Rock").create().await?;
    let punk = tree.genres.make("Punk").under(Some(&rock)).create().await?;
    tree.genres.make("Hardcore").under(Some(&punk)).create().await?;
    assert_eq!(
        common::code(tree.genres.move_to(&rock, Some(&tree.bebop), None).await),
        "invalid_hierarchy"
    );
    assert_eq!(
        common::code(tree.genres.move_to(&rock, Some(&tree.jazz), None).await),
        "invalid_hierarchy"
    );
    assert_eq!(tree.genres.move_to(&rock, Some(&tree.music), None).await?.depth, 2);
    Ok(())
}

#[laravel::test(app = common::create)]
async fn moves_refuse_cycles_and_rewrite_the_subtree(app: Application) -> laravel::Result<()> {
    let _ = &app;
    let tree = tree().await?;
    for (tag, under) in [(&tree.music, &tree.bebop), (&tree.jazz, &tree.jazz)] {
        let error = tree.genres.move_to(tag, Some(under), None).await.unwrap_err();
        assert!(error.to_string().contains("below itself"), "{error}");
    }
    let events = event::fake().only::<TagMoved>();
    let rock = tree.genres.make("Rock").create().await?;
    let moved = tree.genres.move_to(&tree.jazz, Some(&rock), None).await?;
    assert_eq!(moved.parent_id, Some(rock.id));
    let bebop = common::fresh(&tree.bebop).await?;
    assert_eq!(
        (bebop.path, bebop.depth),
        (format!("/{}/{}/", rock.id, tree.jazz.id), 3)
    );
    events.assert_dispatched::<TagMoved>();
    assert!(tree.genres.move_to(&moved, None, None).await?.is_root());
    let bebop = common::fresh(&tree.bebop).await?;
    assert_eq!((bebop.path, bebop.depth), (format!("/{}/", tree.jazz.id), 2));
    Ok(())
}

#[laravel::test(app = common::create)]
async fn positions_shift_siblings_and_reorder(app: Application) -> laravel::Result<()> {
    let _ = &app;
    let tree = tree().await?;
    let rock = tree.genres.make("Rock").create().await?;
    tree.genres.make("Pop").position(Some(0)).create().await?;
    tree.genres.make("Folk").position(Some(1)).create().await?;
    assert_eq!(
        common::slugs(&tree.genres.roots().await?),
        ["pop", "folk", "music", "rock"]
    );
    tree.genres.move_to(&rock, None, Some(0)).await?;
    assert_eq!(
        common::slugs(&tree.genres.roots().await?),
        ["rock", "pop", "folk", "music"]
    );

    let events = event::fake().only::<TagsReordered>();
    let swing = tree.genres.make("Swing").under(Some(&tree.music)).create().await?;
    let cool = tree.genres.make("Cool").under(Some(&tree.music)).create().await?;
    let reordered = tree
        .genres
        .reorder(
            Some(&tree.music),
            vec![(&cool).into(), (&swing).into(), (&tree.jazz).into()],
        )
        .await?;
    assert_eq!(common::slugs(&reordered), ["cool", "swing", "jazz"]);
    assert_eq!(reordered.iter().map(|tag| tag.position).collect::<Vec<_>>(), [0, 1, 2]);
    events.assert_dispatched::<TagsReordered>();
    let partial = tree
        .genres
        .reorder(Some(&tree.music), vec![swing.key_text().into()])
        .await?;
    assert_eq!(common::slugs(&partial), ["swing", "cool", "jazz"]);
    assert_eq!(
        common::code(tree.genres.reorder(Some(&tree.music), vec![(&tree.bebop).into()]).await),
        "tag_not_found"
    );
    assert_eq!(
        common::code(tree.genres.reorder(None, vec![999_999_i64.into()]).await),
        "tag_not_found"
    );
    Ok(())
}

#[laravel::test(app = common::create)]
async fn deletes_refuse_reparent_or_cascade(app: Application) -> laravel::Result<()> {
    let _ = &app;
    let tree = tree().await?;
    let error = tree.genres.delete(&tree.jazz, TagChildren::Refuse).await.unwrap_err();
    assert_eq!(error.error_code(), "tag_has_children");
    assert!(error.to_string().contains("jazz"), "{error}");
    let swing = tree.genres.make("Swing").under(Some(&tree.jazz)).create().await?;
    let cool = tree.genres.make("Cool").under(Some(&tree.bebop)).create().await?;
    let rock = tree.genres.make("Rock").under(Some(&tree.music)).create().await?;
    tree.genres.delete(&tree.jazz, TagChildren::Reparent).await?;
    assert_eq!(common::slugs(&tree.music.children().await?), ["rock", "bebop", "swing"]);
    assert_eq!(common::fresh(&tree.bebop).await?.path, format!("/{}/", tree.music.id));
    let cool = common::fresh(&cool).await?;
    assert_eq!(
        (cool.path, cool.depth),
        (format!("/{}/{}/", tree.music.id, tree.bebop.id), 3)
    );
    assert_eq!(common::fresh(&swing).await?.depth, 2);
    assert_eq!(common::fresh(&rock).await?.position, 1);

    let article = common::article("First").await?;
    article.sync_tags(&tree.bebop, Some("genre")).await?;
    let deleted = tree.genres.delete(&tree.music, TagChildren::Delete).await?;
    assert!(deleted.trashed());
    let live = Tag::query()
        .filter(Tag::live())
        .filter(col("type").eq("genre"))
        .count()
        .await?;
    assert_eq!(live, 0);
    assert!(article.tag_of("genre").await?.is_none());
    assert_eq!(common::fresh(&tree.bebop).await?.usage_count, 0);
    Ok(())
}

#[laravel::test(app = common::create)]
async fn restores_go_top_down_within_the_cap(app: Application) -> laravel::Result<()> {
    let _ = &app;
    let tree = tree().await?;
    tree.genres.delete(&tree.music, TagChildren::Delete).await?;
    let error = tree
        .genres
        .restore(&common::fresh(&tree.jazz).await?)
        .await
        .unwrap_err();
    assert!(error.to_string().contains("restore it first"), "{error}");
    tree.genres.restore(&common::fresh(&tree.music).await?).await?;
    assert!(common::fresh(&tree.jazz).await?.trashed());
    assert!(!tree.genres.restore(&common::fresh(&tree.jazz).await?).await?.trashed());
    assert!(common::fresh(&tree.bebop).await?.trashed());

    let tags = tags().await?;
    tags.define("cat", |rules| rules.hierarchical(Some(2)))?;
    let cats = tags.tag_type("cat")?;
    let a = cats.make("A").create().await?;
    let b = cats.make("B").under(Some(&a)).create().await?;
    cats.delete(&b, TagChildren::Refuse).await?;
    let c = cats.make("C").create().await?;
    let moved = cats.move_to(&common::fresh(&a).await?, Some(&c), None).await?;
    assert_eq!(moved.depth, 2);
    assert_eq!(common::fresh(&b).await?.depth, 3);
    let error = cats.restore(&common::fresh(&b).await?).await.unwrap_err();
    assert!(error.to_string().contains("levels deep"), "{error}");
    cats.move_to(&common::fresh(&a).await?, None, None).await?;
    assert_eq!(cats.restore(&common::fresh(&b).await?).await?.depth, 2);
    Ok(())
}

#[laravel::test(app = common::create)]
async fn trees_build_from_one_query(app: Application) -> laravel::Result<()> {
    let _ = &app;
    let tree = tree().await?;
    let rock = tree.genres.make("Rock").create().await?;
    let forest = tree.genres.tree(None).await?;
    assert_eq!(forest.len(), 2);
    assert_eq!(forest[0].children[0].children[0].tag.id, tree.bebop.id);
    let subtree = tree.genres.tree(Some(&tree.jazz)).await?;
    assert_eq!(subtree.len(), 1);
    assert_eq!(subtree[0].children[0].tag.id, tree.bebop.id);
    assert_ne!(rock.id, tree.music.id);
    let article = create!(common::Article { title: "x" }).await?;
    article.sync_tags(&tree.bebop, Some("genre")).await?;
    assert!(article.has_tag("bebop", Some("genre")).await?);
    Ok(())
}

#[laravel::test(app = common::create)]
async fn a_reparented_subtree_keeps_its_relative_depths(app: Application) -> laravel::Result<()> {
    let _ = &app;
    let tags = tags().await?;
    tags.define("genre", |rules| rules.hierarchical(None).single())?;
    let genres = tags.tag_type("genre")?;
    let music = genres.make("Music").create().await?;
    let jazz = genres.make("Jazz").under(Some(&music)).create().await?;
    let bebop = genres.make("Bebop").under(Some(&jazz)).create().await?;
    let cool = genres.make("Cool").under(Some(&bebop)).create().await?;
    // A trashed parent above live children: what a PHP plain delete leaves behind.
    laravel::db::table("tags")
        .filter(col("id").eq(music.id))
        .update(laravel::db::values! { deleted_at: laravel::now().timestamp() })
        .await?;
    genres.delete(&jazz, TagChildren::Reparent).await?;
    let bebop = common::fresh(&bebop).await?;
    assert_eq!((bebop.path.as_str(), bebop.depth, bebop.parent_id), ("/", 1, None));
    let cool = common::fresh(&cool).await?;
    assert_eq!((cool.path.clone(), cool.depth), (format!("/{}/", bebop.id), 2));
    Ok(())
}

#[laravel::test(app = common::create)]
async fn with_descendants_skips_trashed_descendants(app: Application) -> laravel::Result<()> {
    let _ = &app;
    let tree = tree().await?;
    let article = common::article("Leftover").await?;
    article.sync_tags(&tree.bebop, Some("genre")).await?;
    tree.genres.delete(&tree.bebop, TagChildren::Refuse).await?;
    // A leftover tagging on the trashed tag (the state `tags:repair` reports).
    laravel::db::table("taggables")
        .insert([laravel::db::values! {
            tag_id: tree.bebop.id,
            taggable_type: "Article",
            taggable_id: article.id,
            type: "genre",
        }])
        .await?;
    let host = tags_for_rust_laravel::HostColumns::of::<common::Article>();
    let filter = tags_for_rust_laravel::TagFilter::new(["music"])
        .of_type("genre")
        .with_descendants();
    let found = common::Article::query()
        .filter(tags_for_rust_laravel::scopes::any(&host, &filter).await?)
        .count()
        .await?;
    assert_eq!(found, 0);
    Ok(())
}
