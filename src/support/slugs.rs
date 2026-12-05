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
