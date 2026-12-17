//! The validation rule for tag input (the PHP `TagsRule`): a list of keys or names (one value for
//! a single type), each an existing tag in the readable scopes, free-form names allowed where the
//! type isn't curated, at most the type's (or the rule's) maximum.

use std::collections::BTreeSet;

use laravel::validation::{Field, InputValue, RuleError, ValidationRule};
use package_toolkit_for_rust_laravel::reference::ModelRef;
use package_toolkit_for_rust_laravel::translation;
use serde_json::Value;

use crate::NAMESPACE;
use crate::config::TagsConfig;
use crate::data::TagInput;
use crate::error::TagsError;
use crate::hosts::TaggableRef;
use crate::keys;
use crate::models::Tag;
use crate::names;
use crate::support::{lookup, scope_key, taggings};
use crate::types::TagType;

/// How long an entry a message shows may be.
const SHOWN: usize = 64;

/// The rule. Use it in `#[validate(...)]` or call [`check`](Self::check):
///
/// ```ignore
/// #[laravel::input]
/// #[validate(authenticated)]
/// pub struct StoreArticle {
///     #[validate(TagsRule::of("genre").max(Some(3)))]
///     genres: Vec<String>,
/// }
/// ```
#[derive(Debug, Clone)]
pub struct TagsRule {
    tag_type: String,
    // `None`: unset (the taggable decides); `Some(None)`: global tags only.
    #[allow(clippy::option_option)]
    within: Option<Option<ModelRef>>,
    taggable: Option<TaggableRef>,
    by_id: bool,
    max: Option<i64>,
}

/// Why an entry failed.
enum Failure {
    Invalid(String),
    Unknown(String),
}

fn show(entry: &Value) -> String {
    let text = match entry {
        Value::String(text) => text.clone(),
        Value::Number(number) => number.to_string(),
        other => other.to_string(),
    };
    if text.chars().count() <= SHOWN {
        text
    } else {
        format!("{}...", text.chars().take(SHOWN).collect::<String>())
    }
}

fn message(key: &str, replace: &[(&str, &str)]) -> String {
    translation::trans_with(&format!("{NAMESPACE}::validation.{key}"), replace)
}

impl TagsRule {
    /// The rule for the type `name` (the PHP `TagsRule::for`).
    pub fn of(name: impl Into<String>) -> Self {
        Self {
            tag_type: name.into(),
            within: None,
            taggable: None,
            by_id: false,
            max: None,
        }
    }

    /// Looks names up in `scope` and globally (`None`: globally only).
    #[must_use]
    pub fn within(mut self, scope: Option<ModelRef>) -> Self {
        self.within = Some(scope);
        self
    }

    /// Checks for `taggable`: the type must be allowed on it, and names are looked up in its
    /// scope.
    #[must_use]
    pub fn taggable(mut self, taggable: TaggableRef) -> Self {
        self.taggable = Some(taggable);
        self
    }

    /// Every entry is a key.
    #[must_use]
    pub const fn by_id(mut self) -> Self {
        self.by_id = true;
        self
    }

    /// At most `max` distinct tags (also capped by the type's own maximum).
    #[must_use]
    pub const fn max(mut self, max: Option<i64>) -> Self {
        self.max = max;
        self
    }

    fn scope_keys(&self, tag_type: &TagType) -> Result<Vec<String>, TagsError> {
        if let Some(within) = &self.within {
            return Ok(match within {
                Some(scope) if !tag_type.global_only => {
                    vec![scope_key::of(Some(scope))?, scope_key::GLOBAL.to_owned()]
                }
                _ => vec![scope_key::GLOBAL.to_owned()],
            });
        }
        match &self.taggable {
            Some(taggable) => taggings::candidate_scope_keys(taggable, tag_type),
            None => Ok(vec![scope_key::GLOBAL.to_owned()]),
        }
    }

    /// Checks `value`: `Ok(None)` when it passes, else the message (with `:attribute` left for
    /// the validator to fill).
    ///
    /// # Errors
    ///
    /// An unknown type or a database failure.
    pub async fn check(&self, value: &Value) -> Result<Option<String>, TagsError> {
        let tag_type = crate::tags().await?.registry().resolve(&self.tag_type)?;
        if !value.is_array() && !tag_type.is_single() {
            return Ok(Some(message("list", &[])));
        }
        let entries: Vec<Value> = match value {
            Value::Array(items) => items.clone(),
            other => vec![other.clone()],
        };
        if let Some(taggable) = &self.taggable
            && !tag_type.allows(taggable)
        {
            return Ok(Some(message("not_allowed", &[])));
        }
        let scope_keys = self.scope_keys(&tag_type)?;
        let distinct = if self.by_id {
            self.keys(&tag_type, &entries, &scope_keys).await?
        } else {
            self.entries(&tag_type, &entries, &scope_keys).await?
        };
        let distinct = match distinct {
            Ok(distinct) => distinct,
            Err(Failure::Invalid(entry)) => return Ok(Some(message("invalid", &[("tag", &entry)]))),
            Err(Failure::Unknown(entry)) => return Ok(Some(message("not_found", &[("tag", &entry)]))),
        };
        let max = match (tag_type.max, self.max) {
            (None, mine) => mine,
            (Some(own), None) => Some(own),
            (Some(own), Some(mine)) => Some(own.min(mine)),
        };
        if let Some(max) = max
            && i64::try_from(distinct.len()).unwrap_or(i64::MAX) > max
        {
            let text = translation::choice(
                &format!("{NAMESPACE}::validation.max"),
                max,
                &[("max", &max.to_string())],
            );
            return Ok(Some(text));
        }
        Ok(None)
    }

    async fn entries(
        &self,
        tag_type: &TagType,
        entries: &[Value],
        scope_keys: &[String],
    ) -> Result<Result<BTreeSet<String>, Failure>, TagsError> {
        let mut key_entries = Vec::new();
        let mut names = Vec::new();
        for entry in entries {
            match entry {
                Value::String(text) if matches!(TagInput::Name(text.clone()).normalized(), TagInput::Key(_)) => {
                    key_entries.push(entry.clone());
                }
                _ => names.push(entry.clone()),
            }
        }
        let mut distinct = match self.keys(tag_type, &key_entries, scope_keys).await? {
            Ok(distinct) => distinct,
            Err(failure) => return Ok(Err(failure)),
        };
        match self.names(tag_type, &names, scope_keys).await? {
            Ok(more) => distinct.extend(more),
            Err(failure) => return Ok(Err(failure)),
        }
        Ok(Ok(distinct))
    }

    async fn keys(
        &self,
        tag_type: &TagType,
        entries: &[Value],
        scope_keys: &[String],
    ) -> Result<Result<BTreeSet<String>, Failure>, TagsError> {
        let mut wanted: Vec<(String, Value)> = Vec::new();
        for entry in entries {
            let text = match entry {
                Value::String(text) => text.clone(),
                Value::Number(number) if number.is_i64() || number.is_u64() => number.to_string(),
                other => return Ok(Err(Failure::Invalid(show(other)))),
            };
            if !keys::is_tag_key(&text) {
                return Ok(Err(Failure::Invalid(show(entry))));
            }
            let canonical = keys::canonical(&text);
            if !wanted.iter().any(|(key, _)| *key == canonical) {
                wanted.push((canonical, entry.clone()));
            }
        }
        if wanted.is_empty() {
            return Ok(Ok(BTreeSet::new()));
        }
        let ids: Vec<keys::TagId> = wanted.iter().filter_map(|(key, _)| keys::parse(key)).collect();
        let found: Vec<String> = Tag::query()
            .filter(Tag::live())
            .filter(Tag::tag_type.eq(tag_type.name.clone()))
            .filter(laravel::db::col("tags.scope_key").is_in(scope_keys.to_vec()))
            .filter(Tag::id.is_in(ids))
            .get()
            .await?
            .iter()
            .map(Tag::key_text)
            .collect();
        let mut distinct = BTreeSet::new();
        for (key, entry) in wanted {
            if !found.contains(&key) {
                return Ok(Err(Failure::Unknown(show(&entry))));
            }
            distinct.insert(format!("tag:{key}"));
        }
        Ok(Ok(distinct))
    }

    async fn names(
        &self,
        tag_type: &TagType,
        entries: &[Value],
        scope_keys: &[String],
    ) -> Result<Result<BTreeSet<String>, Failure>, TagsError> {
        let max = TagsConfig::current().name_max();
        let locale = names::current_locale();
        let mut wanted = Vec::new();
        for entry in entries {
            let normalized = entry.as_str().and_then(names::normalize_or_none);
            match normalized {
                Some(name) if !names::slugify(&name, &locale).is_empty() && name.chars().count() <= max => {
                    wanted.push(entry.as_str().unwrap_or_default().to_owned());
                }
                _ => return Ok(Err(Failure::Invalid(show(entry)))),
            }
        }
        let found = lookup::by_strings(tag_type, scope_keys, &wanted, false).await?;
        let mut distinct = BTreeSet::new();
        for name in wanted {
            if let Some((_, tag)) = found.iter().find(|(input, _)| *input == name) {
                distinct.insert(format!("tag:{}", tag.key_text()));
                continue;
            }
            if tag_type.curated {
                return Ok(Err(Failure::Unknown(show(&Value::String(name)))));
            }
            let normalized = names::normalize_or_none(&name).unwrap_or_default();
            distinct.insert(format!("new:{}", names::slugify(&normalized, &locale)));
        }
        Ok(Ok(distinct))
    }
}

/// The request input as JSON.
fn to_json(value: &InputValue) -> Value {
    if let Some(flag) = value.as_bool() {
        Value::Bool(flag)
    } else if let Some(number) = value.as_number() {
        number
            .as_i64()
            .map(Value::from)
            .or_else(|| number.as_f64().map(Value::from))
            .unwrap_or(Value::Null)
    } else if let Some(text) = value.as_str() {
        Value::String(text.to_owned())
    } else if let Some(items) = value.as_array() {
        Value::Array(items.iter().map(to_json).collect())
    } else if let Some(object) = value.as_object() {
        Value::Object(
            object
                .iter()
                .map(|(key, value)| (key.clone(), to_json(value)))
                .collect(),
        )
    } else {
        Value::Null
    }
}

impl ValidationRule for TagsRule {
    async fn validate(&self, field: &Field<'_>) -> Result<(), RuleError> {
        let Some(value) = field.value else {
            return Ok(());
        };
        match self.check(&to_json(value)).await.map_err(crate::error::framework)? {
            None => Ok(()),
            Some(message) => Err(field.reject(message)),
        }
    }
}
