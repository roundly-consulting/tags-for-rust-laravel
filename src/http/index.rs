//! The tag list's filters and sorts (the PHP `TagIndexQuery`), through the query-builder twin.

use laravel::db::{self, Builder, Condition, col};
use laravel::http::Request;
use query_builder_for_rust_laravel::{AllowedFilter, AllowedSort, FilterInput, QueryBuilder, Sort, SortDirection};
use translatable_for_rust_laravel::TranslatableApi;
use translatable_for_rust_laravel::data::TranslationSearch;

use crate::keys;
use crate::models::Tag;
use crate::names;

/// The deepest `filter[depth]` that can match.
const MAX_DEPTH: i64 = 255;

fn nothing() -> Condition {
    db::any(Vec::<Condition>::new())
}

fn everything() -> Condition {
    db::all(Vec::<Condition>::new())
}

/// The `name` sort: by the name in the current locale.
struct NameSort;

impl Sort<Tag> for NameSort {
    fn apply(&self, query: Builder<Tag>, direction: SortDirection, _property: &str) -> Builder<Tag> {
        let locale = names::ensure_locale(&names::current_locale()).unwrap_or_else(|_| names::current_locale());
        let column = col(format!("tags.name->{locale}"));
        query.order_by(match direction {
            SortDirection::Ascending => column.asc(),
            SortDirection::Descending => column.desc(),
        })
    }
}

fn search(value: &FilterInput) -> Condition {
    let term = value.texts().join(",");
    if term.trim().is_empty() {
        return everything();
    }
    names::translatable()
        .search("tags", &TranslationSearch::new(["name"], term))
        .unwrap_or_else(|_| nothing())
}

fn parent(value: &FilterInput) -> Condition {
    match value.as_text() {
        Some("root") => Tag::parent_id.is_null(),
        Some(key) => match keys::parse(key) {
            Some(id) => Tag::parent_id.eq(Some(id)),
            None => nothing(),
        },
        None => nothing(),
    }
}

fn depth(value: &FilterInput) -> Condition {
    let Some(text) = value.as_text() else {
        return nothing();
    };
    if text.is_empty() || !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return nothing();
    }
    let digits = text.trim_start_matches('0');
    if digits.len() > 3 {
        return nothing();
    }
    let depth: i64 = digits.parse().unwrap_or(0);
    if depth > MAX_DEPTH {
        return nothing();
    }
    Tag::depth.eq(depth)
}

fn ids(value: &FilterInput) -> Condition {
    let ids: Vec<keys::TagId> = value.texts().iter().filter_map(|key| keys::parse(key)).collect();
    if ids.is_empty() { nothing() } else { Tag::id.is_in(ids) }
}

fn slug(value: &FilterInput) -> Condition {
    let slugs = value.texts();
    let mut conditions = Vec::new();
    for locale in names::chain() {
        if let Ok(locale) = names::ensure_locale(&locale) {
            conditions.push(col(format!("tags.slug->{locale}")).is_in(slugs.clone()));
        }
    }
    db::any(conditions)
}

/// What `filter[trashed]` asks for, for a manager of `managed` scope keys.
fn trashed(request: &Request, managed: &[String]) -> Condition {
    let live = Tag::live();
    if managed.is_empty() {
        return live;
    }
    let requested = query_builder_for_rust_laravel::QueryBuilderRequest::from_request(request).filter("trashed");
    match requested.as_ref().and_then(FilterInput::as_text) {
        Some("with") => live | col("tags.scope_key").is_in(managed.to_vec()),
        Some("only") => Tag::only_trashed() & col("tags.scope_key").is_in(managed.to_vec()),
        _ => live,
    }
}

/// The list query of `tag_type` in `scope_keys`, filtered and sorted as the request asks; a
/// manager of `managed` may also list deleted tags.
pub(crate) fn query(
    tag_type: &str,
    scope_keys: Vec<String>,
    request: &Request,
    managed: &[String],
) -> laravel::Result<Builder<Tag>> {
    let mut filters = vec![
        AllowedFilter::scope("search", search),
        AllowedFilter::scope("parent", parent),
        AllowedFilter::scope("depth", depth),
        AllowedFilter::scope("ids", ids),
        AllowedFilter::scope("slug", slug),
    ];
    if !managed.is_empty() {
        // Applied by `trashed` below: the default query hides deleted tags, which a filter can't
        // undo.
        filters.push(AllowedFilter::scope("trashed", |_: &FilterInput| everything()));
    }
    let base = Tag::query()
        .filter(Tag::tag_type.eq(tag_type.to_owned()))
        .filter(col("tags.scope_key").is_in(scope_keys))
        .filter(trashed(request, managed));
    let built = QueryBuilder::new(base, request)
        .allowed_filters(filters)
        .allowed_sorts([
            AllowedSort::field("position"),
            AllowedSort::custom("name", NameSort),
            AllowedSort::field("usage_count"),
            AllowedSort::field("created_at"),
        ])
        .default_sort("position")
        .build()?;
    Ok(built.order_by(Tag::id))
}
