//! Finding tags by name (the PHP twin's `TagLookup`): a name is slugified in every locale of the
//! fallback chain, and a tag matches when its slug in that locale is the same.

use laravel::db::{self, Condition, col};

use crate::error::TagsError;
use crate::models::Tag;
use crate::names;
use crate::types::TagType;

/// The slugs one input stands for, per chain locale.
type Slugs = Vec<(String, String)>;

fn slug_of<'a>(slugs: &'a Slugs, locale: &str) -> Option<&'a str> {
    slugs
        .iter()
        .find(|(candidate, _)| candidate == locale)
        .map(|(_, slug)| slug.as_str())
}

/// The candidate slugs of each input (inputs that normalise to nothing are left out), and the
/// chain, in order.
fn candidates(inputs: &[String]) -> (Vec<(String, Slugs)>, Vec<String>) {
    let chain = names::chain();
    let format = names::slug_format();
    let mut found: Vec<(String, Slugs)> = Vec::new();
    for input in inputs {
        if found.iter().any(|(seen, _)| seen == input) {
            continue;
        }
        let Some(name) = names::normalize_or_none(input) else {
            continue;
        };
        let slugs: Slugs = chain
            .iter()
            .filter_map(|locale| {
                let slug = names::slugify_with(&name, locale, &format);
                (!slug.is_empty()).then(|| (locale.clone(), slug))
            })
            .collect();
        if !slugs.is_empty() {
            found.push((input.clone(), slugs));
        }
    }
    (found, chain)
}

/// `slug->{locale} IN (…)` over the chain, OR-ed.
fn slug_condition(candidates: &[(String, Slugs)], chain: &[String]) -> Condition {
    let mut conditions = Vec::new();
    for locale in chain {
        let mut slugs: Vec<String> = Vec::new();
        for (_, candidate) in candidates {
            if let Some(slug) = slug_of(candidate, locale)
                && !slugs.iter().any(|seen| seen == slug)
            {
                slugs.push(slug.to_owned());
            }
        }
        if !slugs.is_empty() {
            conditions.push(col(format!("tags.slug->{locale}")).is_in(slugs));
        }
    }
    db::any(conditions)
}

/// The first tag of `tags` matching `slugs`, by scope key order, then chain order.
fn pick(tags: &[Tag], scope_keys: &[String], chain: &[String], slugs: &Slugs) -> Option<Tag> {
    for scope_key in scope_keys {
        for locale in chain {
            let Some(slug) = slug_of(slugs, locale) else {
                continue;
            };
            if let Some(found) = tags
                .iter()
                .find(|tag| tag.scope_key == *scope_key && tag.slug_for(locale) == Some(slug))
            {
                return Some(found.clone());
            }
        }
    }
    None
}

/// The tag each input names among `scope_keys`, preferring earlier scope keys, then earlier chain
/// locales (the PHP `byStrings`). Live tags, or deleted ones only with `trashed`.
pub(crate) async fn by_strings(
    tag_type: &TagType,
    scope_keys: &[String],
    inputs: &[String],
    trashed: bool,
) -> Result<Vec<(String, Tag)>, TagsError> {
    let (candidates, chain) = candidates(inputs);
    if candidates.is_empty() {
        return Ok(Vec::new());
    }
    let tags = Tag::query()
        .filter(Tag::tag_type.eq(tag_type.name.clone()))
        .filter(if trashed { Tag::only_trashed() } else { Tag::live() })
        .filter(col("tags.scope_key").is_in(scope_keys.to_vec()))
        .filter(slug_condition(&candidates, &chain))
        .order_by(Tag::id)
        .get()
        .await?;
    Ok(candidates
        .iter()
        .filter_map(|(input, slugs)| pick(&tags, scope_keys, &chain, slugs).map(|tag| (input.clone(), tag)))
        .collect())
}

/// Every live tag each input names, one chain level per scope, sorted by key as text (the PHP
/// `allByStrings`): `None` scope keys means every scope.
pub(crate) async fn all_by_strings(
    tag_type: &TagType,
    scope_keys: Option<&[String]>,
    inputs: &[String],
) -> Result<Vec<(String, Vec<Tag>)>, TagsError> {
    let (candidates, chain) = candidates(inputs);
    if candidates.is_empty() {
        return Ok(Vec::new());
    }
    let tags = Tag::query()
        .filter(Tag::tag_type.eq(tag_type.name.clone()))
        .filter(Tag::live())
        .filter(scope_keys.map(|keys| col("tags.scope_key").is_in(keys.to_vec())))
        .filter(slug_condition(&candidates, &chain))
        .order_by(Tag::id)
        .get()
        .await?;
    let mut groups: Vec<(String, Vec<Tag>)> = Vec::new();
    for tag in tags {
        match groups.iter_mut().find(|(key, _)| *key == tag.scope_key) {
            Some((_, group)) => group.push(tag),
            None => groups.push((tag.scope_key.clone(), vec![tag])),
        }
    }
    let mut found = Vec::new();
    for (input, slugs) in &candidates {
        let mut matched: Vec<Tag> = Vec::new();
        for (_, group) in &groups {
            for locale in &chain {
                let Some(slug) = slug_of(slugs, locale) else {
                    continue;
                };
                let level: Vec<Tag> = group
                    .iter()
                    .filter(|tag| tag.slug_for(locale) == Some(slug))
                    .cloned()
                    .collect();
                if !level.is_empty() {
                    matched.extend(level);
                    break;
                }
            }
        }
        if !matched.is_empty() {
            matched.sort_by_key(Tag::key_text);
            found.push((input.clone(), matched));
        }
    }
    Ok(found)
}

/// The tags (trashed included) holding any of `slugs` in the tree of `tag_type` and
/// `scope_key`, by key, optionally locked (the PHP `holders`).
pub(crate) async fn holders(
    tag_type: &str,
    scope_key: &str,
    slugs: &[(String, String)],
    except: Option<&Tag>,
    lock: bool,
) -> Result<Vec<Tag>, TagsError> {
    if slugs.is_empty() {
        return Ok(Vec::new());
    }
    let mut conditions = Vec::new();
    for (locale, slug) in slugs {
        let locale = names::ensure_locale(locale)?;
        conditions.push(col(format!("tags.slug->{locale}")).eq(slug.as_str()));
    }
    let query = Tag::query()
        .filter(Tag::tag_type.eq(tag_type.to_owned()))
        .filter(Tag::scope_key.eq(scope_key.to_owned()))
        .filter(db::any(conditions))
        .filter(except.map(|tag| !Tag::id.eq(tag.id)))
        .order_by(Tag::id);
    let query = if lock { query.lock_for_update() } else { query };
    Ok(query.get().await?)
}

/// The live tag of `tags` that `input` names (the PHP `matchIn`).
pub(crate) fn match_in(tags: &[Tag], scope_keys: &[String], input: &str) -> Option<Tag> {
    let (candidates, chain) = candidates(&[input.to_owned()]);
    let (_, slugs) = candidates.first()?;
    let live: Vec<Tag> = tags.iter().filter(|tag| !tag.trashed()).cloned().collect();
    pick(&live, scope_keys, &chain, slugs)
}
