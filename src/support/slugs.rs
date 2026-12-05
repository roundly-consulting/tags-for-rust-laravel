//! The slug rule of the PHP twin's `TagSlugs` definition, applied before every write: per
//! locale, a manual slug wins; a missing slug follows the name; a renamed locale regenerates its
//! slug unless the type keeps stable slugs. An empty slugified name never writes or wipes a slug.

use translatable_for_rust_laravel::Translations;

use crate::models::Tag;
use crate::names;

/// Applies the rule to `tag`, whose name was `before` (empty on create), with `manual` slugs.
pub(crate) fn follow(tag: &mut Tag, before: &Translations, manual: &Translations, stable: bool) {
    let mut slug = tag.slugs();
    for (locale, name) in tag.name.iter() {
        if manual.get(locale).is_some() {
            continue;
        }
        let current = slug.get(locale).map(str::to_owned);
        let regenerate = match &current {
            None => true,
            Some(_) => !stable && before.get(locale) != Some(name),
        };
        if !regenerate {
            continue;
        }
        let generated = names::slugify(name, locale);
        if !generated.is_empty() && current.as_deref() != Some(generated.as_str()) {
            let _ = slug.set(locale, Some(&generated));
        }
    }
    for (locale, value) in manual.iter() {
        let _ = slug.set(locale, Some(value));
    }
    tag.slug = Some(slug);
}

/// The slugs a draft's names and manual slugs claim, per locale (the PHP `TagStore::slugs`).
pub(crate) fn claimed(name: &Translations, manual: &Translations) -> Vec<(String, String)> {
    let mut slugs: Vec<(String, String)> = name
        .iter()
        .map(|(locale, value)| (locale.to_owned(), names::slugify(value, locale)))
        .collect();
    for (locale, value) in manual.iter() {
        match slugs.iter_mut().find(|(candidate, _)| candidate == locale) {
            Some(entry) => value.clone_into(&mut entry.1),
            None => slugs.push((locale.to_owned(), value.to_owned())),
        }
    }
    slugs
}

/// The unique slug indexes of the tags table: one per supported locale over (`type`, `scope_key`,
/// slug->locale), trashed rows included. The migration creates them; `tags:indexes` adds a later
/// locale's.
pub(crate) fn index_spec() -> sluggable_for_rust_laravel::SlugIndexSpec {
    sluggable_for_rust_laravel::SlugIndexSpec {
        table: "tags".to_owned(),
        column: "slug".to_owned(),
        storage: sluggable_for_rust_laravel::SlugStorage::LocaleMap,
        scope: vec!["type".to_owned(), "scope_key".to_owned()],
        include_trashed: true,
        locales: names::locales(),
        deleted_at: "deleted_at".to_owned(),
        max_length: crate::config::TagsConfig::current().slug_max(),
        connection: None,
    }
}

/// Creates the slug indexes [`index_spec`] plans that are missing (all of them listed, none run,
/// with `dry_run`): the names created and the statements, as `sluggable:indexes` reports them.
pub(crate) async fn ensure_indexes(dry_run: bool) -> Result<(Vec<String>, Vec<String>, usize), crate::TagsError> {
    let spec = index_spec();
    let connection = laravel::db::default_connection()?;
    let planned = sluggable_for_rust_laravel::plan(&spec, sluggable_for_rust_laravel::Engine::of(connection.driver()))
        .map_err(laravel::Error::from)?;
    let (mut created, mut statements, mut present) = (Vec::new(), Vec::new(), 0);
    for index in planned {
        if connection
            .schema()
            .has_index(spec.table.as_str(), index.name.as_str())
            .await?
        {
            present += 1;
            continue;
        }
        let mut wanted = index.statements;
        // A MySQL generated column left by an earlier run is reused, not added twice.
        if let Some(column) = &index.generated_column
            && connection.schema().has_column(&spec.table, column).await?
            && !wanted.is_empty()
        {
            wanted.remove(0);
        }
        if !dry_run {
            for statement in &wanted {
                connection
                    .query(laravel::db::sqlx::AssertSqlSafe(statement.clone()))
                    .unprepared()
                    .await?;
            }
        }
        created.push(index.name);
        statements.extend(wanted);
    }
    Ok((created, statements, present))
}
