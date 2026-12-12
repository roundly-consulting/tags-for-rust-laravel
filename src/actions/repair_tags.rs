use std::collections::{BTreeMap, HashMap};

use laravel::db::{self, col, values};

use crate::data::{RepairOptions, RepairReport};
use crate::error::TagsError;
use crate::keys::{self, TagId};
use crate::models::Tag;
use crate::support::{path, scope_key, tree_lock, tx};

/// Rows per chunk.
const CHUNK: u64 = 500;

/// Repairs drifted data (the PHP `RepairTagsAction`): paths and depths, scope keys, usage counts,
/// taggings of records that no longer exist and taggings of deleted tags. A dry run only counts.
#[derive(Debug, Clone, Copy, Default)]
pub struct RepairTags;

#[derive(Debug, Clone, db::FromRow)]
struct TreeRow {
    #[db(rename = "type")]
    tag_type: String,
    scope_key: String,
}

impl RepairTags {
    /// The action.
    pub const fn new() -> Self {
        Self
    }

    /// Repairs what `options` selects.
    ///
    /// # Errors
    ///
    /// A database failure.
    pub async fn execute(&self, options: RepairOptions) -> Result<RepairReport, TagsError> {
        let scope_keys = if options.scope_keys {
            scope_keys(&options).await?
        } else {
            0
        };
        let (paths, cycles) = if options.paths { paths(&options).await? } else { (0, 0) };
        let (orphans, unresolvable_types) = if options.orphans {
            orphans(&options).await?
        } else {
            (0, Vec::new())
        };
        let trashed_taggings = if options.orphans {
            trashed_taggings(&options).await?
        } else {
            0
        };
        let counts = if options.counts { counts(&options).await? } else { 0 };
        Ok(RepairReport {
            paths,
            cycles,
            scope_keys,
            counts,
            orphans,
            unresolvable_types,
            dry_run: options.dry_run,
            trashed_taggings,
        })
    }
}

fn of_type(options: &RepairOptions) -> Option<db::Condition> {
    options.tag_type.as_deref().map(|name| col("tags.type").eq(name))
}

async fn paths(options: &RepairOptions) -> Result<(u64, u64), TagsError> {
    let trees: Vec<TreeRow> = db::table("tags")
        .select(["type", "scope_key"])
        .distinct()
        .filter(of_type(options))
        .order_by("type")
        .order_by("scope_key")
        .get()
        .await?;
    let (mut fixed, mut cycles) = (0, 0);
    for tree in trees {
        let dry_run = options.dry_run;
        let (tree_fixed, tree_cycles) = if dry_run {
            repair_tree(&tree.tag_type, &tree.scope_key, true, false).await?
        } else {
            tx::run(move |nested| {
                let tree = tree.clone();
                async move {
                    tree_lock::lock(&tree.tag_type, &tree.scope_key).await?;
                    repair_tree(&tree.tag_type, &tree.scope_key, false, nested).await
                }
            })
            .await?
        };
        fixed += tree_fixed;
        cycles += tree_cycles;
    }
    Ok((fixed, cycles))
}

async fn repair_tree(tag_type: &str, scope: &str, dry_run: bool, nested: bool) -> Result<(u64, u64), TagsError> {
    let query = || {
        Tag::query()
            .filter(Tag::tag_type.eq(tag_type.to_owned()))
            .filter(Tag::scope_key.eq(scope.to_owned()))
            .order_by(Tag::id)
    };
    if !dry_run {
        tree_lock::lock_tags(query().pluck(Tag::id).await?).await?;
    }
    let tags = if !dry_run && nested {
        query().lock_for_update().get().await?
    } else {
        query().get().await?
    };
    let by_key: HashMap<String, &Tag> = tags.iter().map(|tag| (tag.key_text(), tag)).collect();
    let (mut fixed, mut cycles) = (0, 0);
    let mut drifted: HashMap<String, bool> = HashMap::new();
    for tag in &tags {
        let mut chain: Vec<String> = Vec::new();
        let mut current = tag;
        let mut cyclic = false;
        let mut split = false;
        while let Some(parent_key) = current.parent_text() {
            if chain.contains(&parent_key) || parent_key == tag.key_text() {
                cyclic = true;
                break;
            }
            let Some(parent) = by_key.get(&parent_key) else {
                split = if let Some(known) = drifted.get(&parent_key) {
                    *known
                } else {
                    let found = split_by_scope_key(current, &parent_key).await?;
                    drifted.insert(parent_key.clone(), found);
                    found
                };
                break;
            };
            chain.insert(0, parent_key);
            current = parent;
        }
        if cyclic {
            cycles += 1;
            continue;
        }
        if split {
            continue;
        }
        let expected = if chain.is_empty() {
            path::ROOT.to_owned()
        } else {
            format!("/{}/", chain.join("/"))
        };
        let depth = i64::try_from(chain.len()).unwrap_or(i64::MAX) + 1;
        if tag.path != expected || tag.depth != depth {
            fixed += 1;
            if !dry_run {
                db::table("tags")
                    .filter(col("id").eq(tag.id))
                    .update(values! { path: expected, depth: depth })
                    .await?;
            }
        }
    }
    Ok((fixed, cycles))
}

/// Whether the missing parent is in the same tree but a drifted scope key hides it.
async fn split_by_scope_key(child: &Tag, parent_key: &str) -> Result<bool, TagsError> {
    let Some(key) = keys::parse(parent_key) else {
        return Ok(false);
    };
    let Some(parent) = Tag::query().filter(Tag::id.eq(key)).first().await? else {
        return Ok(false);
    };
    Ok(parent.tag_type == child.tag_type
        && scope_key::from_columns(parent.scope_type.as_deref(), parent.scope_id).ok()
            == scope_key::from_columns(child.scope_type.as_deref(), child.scope_id).ok())
}

/// The tags `options` covers, a chunk at a time by key.
async fn chunk_after(options: &RepairOptions, after: Option<TagId>) -> Result<Vec<Tag>, TagsError> {
    let page = Tag::query()
        .filter(of_type(options))
        .filter(after.map(|key| Tag::id.gt(key)))
        .order_by(Tag::id)
        .limit(CHUNK)
        .get()
        .await?;
    crate::keys::advanced(after, &page)?;
    Ok(page)
}

async fn scope_keys(options: &RepairOptions) -> Result<u64, TagsError> {
    let mut fixed = 0;
    let mut after = None;
    loop {
        let page = chunk_after(options, after).await?;
        let Some(last) = page.last() else {
            break;
        };
        after = Some(last.id);
        for tag in &page {
            let Ok(expected) = scope_key::from_columns(tag.scope_type.as_deref(), tag.scope_id) else {
                continue;
            };
            if tag.scope_key != expected {
                fixed += 1;
                if !options.dry_run {
                    db::table("tags")
                        .filter(col("id").eq(tag.id))
                        .update(values! { scope_key: expected })
                        .await?;
                }
            }
        }
    }
    Ok(fixed)
}

async fn orphans(options: &RepairOptions) -> Result<(u64, Vec<String>), TagsError> {
    let morphs: Vec<String> = db::table("taggables").distinct().pluck("taggable_type").await?;
    let hosts = crate::tags().await?.registry().hosts();
    let mut removed = 0;
    let mut unresolvable = Vec::new();
    let mut affected: Vec<TagId> = Vec::new();
    for morph in morphs {
        let Some(model) = hosts.taggable_by_morph(&morph).or_else(|| hosts.scope_by_morph(&morph)) else {
            unresolvable.push(morph);
            continue;
        };
        let orphans = || {
            db::table("taggables")
                .filter(col("taggable_type").eq(morph.as_str()))
                .filter(col("taggable_id").is_not_in(db::table(model.table.as_str()).select([model.key.as_str()])))
                .filter(options.tag_type.as_deref().map(|name| col("type").eq(name)))
        };
        if options.dry_run {
            removed += orphans().count().await?;
            continue;
        }
        let keys: Vec<TagId> = orphans().distinct().pluck("tag_id").await?;
        for key in keys {
            if !affected.contains(&key) {
                affected.push(key);
            }
        }
        removed += orphans().delete().await?;
    }
    for chunk in affected.chunks(500) {
        let keys = chunk.to_vec();
        tx::run(move |_nested| {
            let keys = keys.clone();
            async move { recount(&keys, false).await }
        })
        .await?;
    }
    Ok((removed, unresolvable))
}

async fn trashed_taggings(options: &RepairOptions) -> Result<u64, TagsError> {
    let trashed = || {
        db::table("tags")
            .select(["id"])
            .filter(col("deleted_at").is_not_null())
            .filter(options.tag_type.as_deref().map(|name| col("type").eq(name)))
    };
    let taggings = db::table("taggables").filter(col("tag_id").is_in(trashed()));
    if options.dry_run {
        return Ok(taggings.count().await?);
    }
    let removed = taggings.delete().await?;
    if removed > 0 {
        db::table("tags")
            .filter(col("deleted_at").is_not_null())
            .filter(options.tag_type.as_deref().map(|name| col("type").eq(name)))
            .filter(col("usage_count").gt(0))
            .update(values! { usage_count: 0_i64 })
            .await?;
    }
    Ok(removed)
}

async fn counts(options: &RepairOptions) -> Result<u64, TagsError> {
    let mut fixed = 0;
    let mut after = None;
    loop {
        let page = chunk_after(options, after).await?;
        let Some(last) = page.last() else {
            break;
        };
        after = Some(last.id);
        let keys: Vec<TagId> = page.iter().map(|tag| tag.id).collect();
        fixed += if options.dry_run {
            recount(&keys, true).await?
        } else {
            tx::run(move |_nested| {
                let keys = keys.clone();
                async move { recount(&keys, false).await }
            })
            .await?
        };
    }
    Ok(fixed)
}

async fn recount(keys: &[TagId], dry_run: bool) -> Result<u64, TagsError> {
    #[derive(db::FromRow)]
    struct Count {
        tag_id: TagId,
        aggregate: i64,
    }
    let query = Tag::query().filter(Tag::id.is_in(keys.to_vec())).order_by(Tag::id);
    let tags = if dry_run {
        query.get().await?
    } else {
        query.lock_for_update().get().await?
    };
    let actual: Vec<Count> = db::table("taggables")
        .select((col("tag_id"), col("tag_id").count().alias("aggregate")))
        .filter(col("tag_id").is_in(keys.to_vec()))
        .group_by(["tag_id"])
        .get()
        .await?;
    let actual: BTreeMap<String, i64> = actual
        .into_iter()
        .map(|row| (keys::text(&row.tag_id), row.aggregate))
        .collect();
    let mut fixed = 0;
    for tag in tags {
        let count = actual.get(&tag.key_text()).copied().unwrap_or(0);
        if tag.usage_count != count {
            fixed += 1;
            if !dry_run {
                db::table("tags")
                    .filter(col("id").eq(tag.id))
                    .update(values! { usage_count: count })
                    .await?;
            }
        }
    }
    Ok(fixed)
}
