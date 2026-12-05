//! Read models (the PHP twin's `Queries`): trees, ancestors, popular tags and suggestions.

use laravel::db::{self, Condition, col};
use translatable_for_rust_laravel::TranslatableApi;
use translatable_for_rust_laravel::data::TranslationSearch;

use crate::config::TagsConfig;
use crate::data::TagNode;
use crate::error::TagsError;
use crate::models::Tag;
use crate::names;
use crate::support::{path, tree_lock};
use crate::types::TagType;

/// The live tags of `tag_type` in `scope_keys` as a forest (the PHP `BuildTagTree`), or the
/// subtree of `root`. Children are ordered by position then key.
pub(crate) async fn tree(
    tag_type: &TagType,
    scope_keys: &[String],
    root: Option<&Tag>,
) -> Result<Vec<TagNode>, TagsError> {
    let tags = Tag::query()
        .filter(Tag::live())
        .filter(Tag::tag_type.eq(tag_type.name.clone()))
        .filter(col("tags.scope_key").is_in(scope_keys.to_vec()))
        .filter(root.map(|root| tree_lock::descendants_of(root) | Tag::id.eq(root.id)))
        .order_by(Tag::depth)
        .order_by(Tag::position)
        .order_by(Tag::id)
        .get()
        .await?;
    Ok(forest(&tags, root))
}

/// Assembles `tags` (ordered by depth, position, key) into nodes.
pub(crate) fn forest(tags: &[Tag], root: Option<&Tag>) -> Vec<TagNode> {
    let keys: Vec<String> = tags.iter().map(Tag::key_text).collect();
    let mut children: Vec<(String, Vec<&Tag>)> = Vec::new();
    let mut tops: Vec<&Tag> = Vec::new();
    for tag in tags {
        let is_root = root.is_some_and(|root| root.id == tag.id);
        match tag.parent_text() {
            Some(parent) if keys.contains(&parent) && !is_root => {
                match children.iter_mut().find(|(key, _)| *key == parent) {
                    Some((_, list)) => list.push(tag),
                    None => children.push((parent, vec![tag])),
                }
            }
            _ if root.is_none() || is_root => tops.push(tag),
            _ => {}
        }
    }
    tops.into_iter().map(|tag| node(tag, &children)).collect()
}

fn node(tag: &Tag, children: &[(String, Vec<&Tag>)]) -> TagNode {
    let key = tag.key_text();
    let kids = children
        .iter()
        .find(|(parent, _)| *parent == key)
        .map_or_default(|(_, list)| list.iter().map(|child| node(child, children)).collect());
    TagNode {
        tag: tag.clone(),
        children: kids,
    }
}

/// The live ancestors of each tag, root first, loaded in one query (the PHP `LoadAncestors`).
pub(crate) async fn ancestors_of(tags: &[Tag]) -> Result<Vec<Vec<Tag>>, TagsError> {
    let mut keys: Vec<crate::keys::TagId> = Vec::new();
    for tag in tags {
        for key in path::ancestor_keys(&tag.path) {
            if let Some(id) = crate::keys::parse(&key)
                && !keys.contains(&id)
            {
                keys.push(id);
            }
        }
    }
    let found = if keys.is_empty() {
        Vec::new()
    } else {
        Tag::query()
            .filter(Tag::live())
            .filter(Tag::id.is_in(keys))
            .get()
            .await?
    };
    Ok(tags
        .iter()
        .map(|tag| {
            path::ancestor_keys(&tag.path)
                .iter()
                .filter_map(|key| found.iter().find(|candidate| candidate.key_text() == *key).cloned())
                .collect()
        })
        .collect())
}

/// Where popular tags are counted.
#[derive(Debug, Clone)]
pub struct PopularOn {
    /// The taggable's morph name.
    pub morph: String,
    /// The taggable's table.
    pub table: String,
    /// The taggable's key column.
    pub key: String,
    /// Only records matching this condition count (the PHP `$where`).
    pub condition: Option<Condition>,
}

impl PopularOn {
    /// Counts the records of the model `M` (the PHP `on: Article::class`).
    pub fn of<M: laravel::model::Model>() -> Self {
        Self {
            morph: M::META.morph.to_owned(),
            table: M::META.table.to_owned(),
            key: M::META.key.name().to_owned(),
            condition: None,
        }
    }

    /// Counts only the records matching `condition`, on the model's columns (the PHP `where:`).
    #[must_use]
    pub fn filter(mut self, condition: impl Into<Condition>) -> Self {
        self.condition = Some(condition.into());
        self
    }
}

/// The most used live tags (the PHP `PopularTags`): by `usage_count`, or, `on` a taggable, by how
/// many of its records carry them. Ties go to the lower key.
pub(crate) async fn popular(
    tag_type: &TagType,
    scope_keys: &[String],
    limit: Option<i64>,
    on: Option<&PopularOn>,
) -> Result<Vec<Tag>, TagsError> {
    let config = TagsConfig::current();
    let limit = limit
        .unwrap_or(config.popular_limit)
        .min(config.popular_max_limit)
        .max(1);
    let limit = u64::try_from(limit).unwrap_or(1);
    let query = Tag::query()
        .filter(Tag::live())
        .filter(Tag::tag_type.eq(tag_type.name.clone()))
        .filter(col("tags.scope_key").is_in(scope_keys.to_vec()));
    let Some(on) = on else {
        return Ok(query
            .filter(Tag::usage_count.gt(0))
            .order_by(Tag::usage_count.desc())
            .order_by(Tag::id)
            .limit(limit)
            .get()
            .await?);
    };
    let taggings = || {
        db::table("taggables")
            .filter(col("taggables.tag_id").eq(col("tags.id")))
            .filter(col("taggables.taggable_type").eq(on.morph.as_str()))
            .filter(on.condition.clone().map(|condition| {
                col("taggables.taggable_id").is_in(
                    db::table(on.table.as_str())
                        .select([format!("{}.{}", on.table, on.key)])
                        .filter(condition),
                )
            }))
    };
    let count = taggings().select([db::raw!("count(*)")]);
    Ok(query
        .filter(db::exists(taggings()))
        .order_by(count.desc())
        .order_by(Tag::id)
        .limit(limit)
        .get()
        .await?)
}

/// Live tags whose slug starts with the term, then ones whose name contains it (the PHP
/// `SuggestTags`); most used first.
pub(crate) async fn suggest(
    tag_type: &TagType,
    scope_keys: &[String],
    term: &str,
    limit: Option<i64>,
) -> Result<Vec<Tag>, TagsError> {
    let config = TagsConfig::current();
    let limit = limit
        .unwrap_or(config.suggest_limit)
        .min(config.suggest_max_limit)
        .max(1);
    let limit = u64::try_from(limit).unwrap_or(1);
    let Some(term) = names::normalize_or_none(term) else {
        return Ok(Vec::new());
    };
    let mut prefixes = Vec::new();
    for locale in names::locales() {
        let prefix = names::slugify(&term, &locale);
        if !prefix.is_empty() {
            let locale = names::ensure_locale(&locale)?;
            prefixes.push(col(format!("tags.slug->{locale}")).starts_with(prefix));
        }
    }
    if prefixes.is_empty() {
        return Ok(Vec::new());
    }
    let base = || {
        Tag::query()
            .filter(Tag::live())
            .filter(Tag::tag_type.eq(tag_type.name.clone()))
            .filter(col("tags.scope_key").is_in(scope_keys.to_vec()))
            .order_by(Tag::usage_count.desc())
            .order_by(Tag::id)
    };
    let mut found = base().filter(db::any(prefixes)).limit(limit).get().await?;
    if found.len() as u64 >= limit {
        return Ok(found);
    }
    let search = names::translatable()
        .search("tags", &TranslationSearch::new(["name"], term))
        .map_err(|_| TagsError::invalid("messages.invalid.invalid_locale"))?;
    let seen: Vec<_> = found.iter().map(|tag| tag.id).collect();
    let containing = base()
        .filter(search)
        .filter(Tag::id.is_not_in(seen))
        .limit(limit - found.len() as u64)
        .get()
        .await?;
    found.extend(containing);
    Ok(found)
}
