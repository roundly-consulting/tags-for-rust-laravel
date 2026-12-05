//! Names, slugs and attributes (the PHP twin's `TagName`, `TagSlugs` and `TagAttributes`): pure
//! normalisers every write runs, pinned against the PHP twin by the `names.json` golden.

use std::sync::LazyLock;

use laravel::context::Context;
use package_toolkit_for_rust_laravel::locale;
use regex::Regex;
use sluggable_for_rust_laravel::{SlugFormat, SluggableConfig};
use translatable_for_rust_laravel::{TranslatableApi, TranslatableConfig, TranslatableManager, Translations};

use crate::config::TagsConfig;
use crate::data::Localized;
use crate::error::TagsError;

/// The highest position a tag may hold (a signed 32-bit integer, the column's range everywhere).
pub const MAX_POSITION: i64 = 2_147_483_647;

fn pattern(source: &str) -> Option<Regex> {
    Regex::new(source).ok()
}

static FORMAT_CHARS: LazyLock<Option<Regex>> = LazyLock::new(|| pattern(r"\p{Cf}+"));
static SPACES: LazyLock<Option<Regex>> = LazyLock::new(|| pattern(r"[\p{Cc}\s]+"));
static COLOR: LazyLock<Option<Regex>> = LazyLock::new(|| pattern(r"(?i)\A#[0-9a-f]{6}\z"));
static ICON_FORBIDDEN: LazyLock<Option<Regex>> = LazyLock::new(|| pattern(r#"[\s\p{Cc}<>"'`]"#));
static DESCRIPTION_CONTROL: LazyLock<Option<Regex>> = LazyLock::new(|| pattern(r"[^\P{Cc}\n\r\t]"));
static MARKUP: LazyLock<Option<Regex>> = LazyLock::new(|| pattern(r"(?i)</?[a-z!?][^>]*>"));

fn is_match(regex: &LazyLock<Option<Regex>>, value: &str) -> bool {
    regex.as_ref().is_some_and(|regex| regex.is_match(value))
}

fn replace(regex: &LazyLock<Option<Regex>>, value: &str, with: &str) -> String {
    match regex.as_ref() {
        Some(regex) => regex.replace_all(value, with).into_owned(),
        None => value.to_owned(),
    }
}

/// PHP's `trim()`: spaces, tabs, newlines, NUL and vertical tabs only.
pub(crate) fn php_trim(value: &str) -> &str {
    value.trim_matches([' ', '\t', '\n', '\r', '\0', '\u{0B}'])
}

/// The translatable API of the running application, built from its settings (or the defaults
/// outside one), so the normalisers stay synchronous.
pub(crate) fn translatable() -> TranslatableManager {
    let config = Context::current()
        .and_then(|_| laravel::config().get::<TranslatableConfig>().cloned())
        .unwrap_or_else(TranslatableConfig::defaults);
    TranslatableManager::from_config(config)
}

fn sluggable_config() -> SluggableConfig {
    Context::current()
        .and_then(|_| laravel::config().get::<SluggableConfig>().cloned())
        .unwrap_or_else(SluggableConfig::defaults)
}

/// The current locale.
pub fn current_locale() -> String {
    locale::current()
}

/// `locale` when it is a well-formed locale key (the PHP `TagName::ensureLocale`).
///
/// # Errors
///
/// [`TagsError::InvalidTag`] (`invalid_locale`) otherwise.
pub fn ensure_locale(locale: &str) -> Result<String, TagsError> {
    translatable()
        .ensure_locale(locale, false)
        .map_err(|_| TagsError::invalid("messages.invalid.invalid_locale"))
}

/// Keeps only the supported locales of `pairs`, in order (the PHP `Translatable::fromInput`).
fn supported_only(pairs: Vec<(String, String)>) -> Translations {
    let supported = translatable().supported();
    let pairs: Vec<(String, String)> = pairs
        .into_iter()
        .filter(|(locale, value)| supported.contains(locale) && !value.is_empty())
        .collect();
    Translations::from_pairs(pairs).unwrap_or_default()
}

/// One normalised name: invisible format characters removed, whitespace and control runs
/// collapsed to one space, trimmed, never blank, at most `TAGS_NAMES_MAX_LENGTH` characters.
///
/// # Errors
///
/// [`TagsError::InvalidTag`] for a blank or too long name.
pub fn normalize(name: &str) -> Result<String, TagsError> {
    let name = replace(&FORMAT_CHARS, name, "");
    let name = replace(&SPACES, &name, " ");
    let name = php_trim(&name);
    if name.is_empty() {
        return Err(TagsError::invalid("messages.invalid.blank_name"));
    }
    let max = TagsConfig::current().name_max();
    if name.chars().count() > max {
        return Err(TagsError::invalid_with(
            "messages.invalid.name_too_long",
            &[("max", &max.to_string())],
        ));
    }
    Ok(name.to_owned())
}

/// [`normalize`], `None` for a name it refuses.
pub fn normalize_or_none(name: &str) -> Option<String> {
    normalize(name).ok()
}

/// A name input as a normalised locale map (the PHP `TagName::map`): a plain string names the
/// current locale; a map keeps its non-blank values of supported locales. Every name must yield
/// a slug.
///
/// # Errors
///
/// [`TagsError::InvalidTag`] for a malformed locale, a blank map, a plain string in an unsupported
/// current locale, or a name without letters or digits.
pub fn name_map(input: &Localized) -> Result<Translations, TagsError> {
    let map = match input {
        Localized::Text(text) => {
            let name = normalize(text)?;
            let map = supported_only(vec![(current_locale(), name)]);
            if map.is_empty() {
                return Err(TagsError::invalid_with(
                    "messages.invalid.unsupported_locale",
                    &[("locale", &current_locale())],
                ));
            }
            map
        }
        Localized::Map(pairs) => {
            let mut normalised: Vec<(String, String)> = Vec::new();
            for (locale, value) in pairs {
                ensure_locale(locale)?;
                let Some(value) = value else { continue };
                if php_trim(value).is_empty() {
                    continue;
                }
                let name = normalize(value)?;
                match normalised.iter_mut().find(|(known, _)| known == locale) {
                    Some(entry) => entry.1 = name,
                    None => normalised.push((locale.clone(), name)),
                }
            }
            supported_only(normalised)
        }
    };
    if map.is_empty() {
        return Err(TagsError::invalid("messages.invalid.blank_name"));
    }
    for (locale, name) in map.iter() {
        if slugify(name, locale).is_empty() {
            return Err(TagsError::invalid("messages.invalid.unsluggable"));
        }
    }
    Ok(map)
}

/// The name to look a map up by: the current locale's, else the first.
pub fn lookup_name(map: &Translations) -> String {
    map.get(&current_locale())
        .or_else(|| map.iter().next().map(|(_, name)| name))
        .unwrap_or_default()
        .to_owned()
}

/// The slug format: the separator, length, dictionary and unicode settings of `TAGS_SLUGS_*`
/// over sluggable's defaults (the PHP `TagSlugs::definition`).
pub fn slug_format() -> SlugFormat {
    let config = TagsConfig::current();
    let sluggable = sluggable_config();
    SlugFormat {
        separator: config.slugs_separator.clone(),
        max_length: config.slug_max(),
        max_words: sluggable
            .max_words
            .map(|words| usize::try_from(words.get()).unwrap_or(1)),
        dictionary: config.slug_dictionary().unwrap_or_default(),
        lowercase: sluggable.lowercase,
        unicode: config.slugs_unicode,
        reserved: Vec::new(),
        slugger: None,
        max_source_length: usize::try_from(sluggable.max_source_length.get()).unwrap_or(2000),
    }
}

/// The transliteration language of a locale (`pt-BR` reads `pt_BR`).
fn language_for(locale: &str) -> String {
    locale.replace('-', "_")
}

/// The slug of `input` in `locale` (the PHP `TagSlugs::slugify`): `""` when it has no letters or
/// digits.
pub fn slugify(input: &str, locale: &str) -> String {
    slugify_with(input, locale, &slug_format())
}

pub(crate) fn slugify_with(input: &str, locale: &str, format: &SlugFormat) -> String {
    sluggable_for_rust_laravel::slugify(input, format, Some(&language_for(locale)), Some(locale)).unwrap_or_default()
}

/// Whether `slug` is already a slug in `locale`.
pub fn is_normalised(slug: &str, locale: &str) -> bool {
    !slug.is_empty() && slugify(slug, locale) == slug
}

/// The locales a lookup tries, in order: the current one, the fallback, then every supported one.
pub fn chain() -> Vec<String> {
    let api = translatable();
    let mut chain = vec![api.current_locale()];
    chain.extend(api.fallback_locale().filter(|locale| !locale.is_empty()));
    chain.extend(api.supported());
    let mut distinct: Vec<String> = Vec::new();
    for locale in chain {
        if translatable_for_rust_laravel::TranslatableApi::ensure_locale(&api, &locale, false).is_ok()
            && !distinct.contains(&locale)
        {
            distinct.push(locale);
        }
    }
    distinct
}

/// The supported locales (each gets a unique slug index).
pub fn locales() -> Vec<String> {
    translatable().supported()
}

/// A colour as lowercase `#rrggbb`.
///
/// # Errors
///
/// [`TagsError::InvalidTag`] for anything but a six-digit hex colour.
pub fn color(color: Option<&str>) -> Result<Option<String>, TagsError> {
    let Some(color) = color else { return Ok(None) };
    if !is_match(&COLOR, color) {
        return Err(TagsError::invalid("messages.invalid.color"));
    }
    Ok(Some(color.to_lowercase()))
}

/// An icon: an identifier or emoji of at most 64 characters, without spaces or markup.
///
/// # Errors
///
/// [`TagsError::InvalidTag`] otherwise.
pub fn icon(icon: Option<&str>) -> Result<Option<String>, TagsError> {
    let Some(icon) = icon else { return Ok(None) };
    if icon.is_empty() || icon.chars().count() > 64 || is_match(&ICON_FORBIDDEN, icon) {
        return Err(TagsError::invalid("messages.invalid.icon"));
    }
    Ok(Some(icon.to_owned()))
}

fn pairs_of(input: &Localized) -> Vec<(String, Option<String>)> {
    match input {
        Localized::Text(text) => vec![(current_locale(), Some(text.clone()))],
        Localized::Map(pairs) => pairs.clone(),
    }
}

/// A description as a locale map of plain text: blank locales are left out, markup and control
/// characters refused.
///
/// # Errors
///
/// [`TagsError::InvalidTag`] for a malformed locale, markup, control characters or a too long
/// text.
pub fn description(input: Option<&Localized>) -> Result<Translations, TagsError> {
    let Some(input) = input else {
        return Ok(Translations::new());
    };
    let max = TagsConfig::current().description_max();
    let mut map: Vec<(String, String)> = Vec::new();
    for (locale, text) in pairs_of(input) {
        ensure_locale(&locale)?;
        let Some(text) = text else { continue };
        let text = php_trim(&text);
        if text.is_empty() {
            continue;
        }
        if is_match(&DESCRIPTION_CONTROL, text) || is_match(&MARKUP, text) {
            return Err(TagsError::invalid("messages.invalid.description"));
        }
        if text.chars().count() > max {
            return Err(TagsError::invalid_with(
                "messages.invalid.description_too_long",
                &[("max", &max.to_string())],
            ));
        }
        map.retain(|(known, _)| *known != locale);
        map.push((locale, text.to_owned()));
    }
    Ok(supported_only(map))
}

/// The locales a description input clears (blank or `None` values).
///
/// # Errors
///
/// [`TagsError::InvalidTag`] for a malformed locale.
pub fn cleared_locales(input: Option<&Localized>) -> Result<Vec<String>, TagsError> {
    let Some(input) = input else { return Ok(Vec::new()) };
    let mut cleared = Vec::new();
    for (locale, text) in pairs_of(input) {
        if text.as_deref().is_none_or(|text| php_trim(text).is_empty()) {
            cleared.push(ensure_locale(&locale)?);
        }
    }
    Ok(cleared)
}

/// Manual slugs as a locale map: each must already be a slug in its locale.
///
/// # Errors
///
/// [`TagsError::InvalidTag`] for a malformed locale, a value that isn't a slug, or a too long one.
pub fn slug(input: Option<&Localized>) -> Result<Translations, TagsError> {
    let Some(input) = input else {
        return Ok(Translations::new());
    };
    let max = TagsConfig::current().slug_max();
    let mut map: Vec<(String, String)> = Vec::new();
    for (locale, value) in pairs_of(input) {
        let locale = ensure_locale(&locale)?;
        let Some(value) = value else {
            return Err(TagsError::invalid("messages.invalid.slug"));
        };
        if !is_normalised(&value, &locale) || value.chars().count() > max {
            return Err(TagsError::invalid("messages.invalid.slug"));
        }
        map.retain(|(known, _)| *known != locale);
        map.push((locale, value));
    }
    Ok(supported_only(map))
}

/// A position from 0 to [`MAX_POSITION`].
///
/// # Errors
///
/// [`TagsError::InvalidTag`] outside that range.
pub fn position(position: Option<i64>) -> Result<Option<i64>, TagsError> {
    match position {
        Some(value) if !(0..=MAX_POSITION).contains(&value) => Err(TagsError::invalid_position()),
        other => Ok(other),
    }
}

#[cfg(test)]
mod tests {
    use serde::Serialize;
    use serde_json::{Map, Value, json};

    use super::*;

    const DIR: &str = env!("CARGO_MANIFEST_DIR");

    /// A locale map as PHP encodes it: `[]` when empty.
    fn php_map(map: &Translations) -> Value {
        if map.is_empty() {
            return json!([]);
        }
        Value::Object(
            map.iter()
                .map(|(locale, value)| ((*locale).to_owned(), json!(value)))
                .collect(),
        )
    }

    fn outcome<T: Serialize>(result: Result<T, TagsError>) -> Value {
        match result {
            Ok(value) => json!({ "value": value }),
            Err(error) => json!({ "error": error.error_code() }),
        }
    }

    fn map_outcome(result: Result<Translations, TagsError>) -> Value {
        match result {
            Ok(map) => json!({ "value": php_map(&map) }),
            Err(error) => json!({ "error": error.error_code() }),
        }
    }

    fn localized(input: &Value) -> Localized {
        match input {
            Value::Object(map) => Localized::Map(
                map.iter()
                    .map(|(locale, value)| (locale.clone(), value.as_str().map(str::to_owned)))
                    .collect(),
            ),
            other => Localized::Text(other.as_str().unwrap_or_default().to_owned()),
        }
    }

    fn rows(golden: &Value, list: &str) -> Vec<Value> {
        golden[list].as_array().cloned().unwrap_or_default()
    }

    fn rebuild(golden: &Value, list: &str, field: &str, run: impl Fn(&Value) -> Value) -> Value {
        Value::Array(
            rows(golden, list)
                .iter()
                .map(|row| {
                    let mut out = Map::new();
                    out.insert("input".to_owned(), row["input"].clone());
                    out.insert(field.to_owned(), run(&row["input"]));
                    Value::Object(out)
                })
                .collect(),
        )
    }

    #[test]
    fn names_slugs_and_attributes_match_the_php_twin() {
        let golden = testing_for_rust_laravel::goldens::json(DIR, "contract/names.json");
        let names: Vec<Value> = rows(&golden, "names")
            .iter()
            .map(|row| {
                let name = row["input"].as_str().unwrap_or_default();
                json!({
                    "input": name,
                    "normalized": outcome(normalize(name)),
                    "slugs": { "en": slugify(name, "en"), "sk": slugify(name, "sk"), "de": slugify(name, "de") },
                    "map": map_outcome(name_map(&Localized::Text(name.to_owned()))),
                })
            })
            .collect();
        let actual = json!({
            "names": names,
            "maps": rebuild(&golden, "maps", "map", |input| map_outcome(name_map(&localized(input)))),
            "colors": rebuild(&golden, "colors", "color", |input| outcome(color(input.as_str()))),
            "icons": rebuild(&golden, "icons", "icon", |input| outcome(icon(input.as_str()))),
            "descriptions": rebuild(&golden, "descriptions", "description", |input| {
                map_outcome(description(Some(&localized(input))))
            }),
            "slugs": rebuild(&golden, "slugs", "slug", |input| map_outcome(slug(Some(&localized(input))))),
        });
        testing_for_rust_laravel::goldens::assert_json_matches(DIR, "contract/names.json", &actual);
    }
}
