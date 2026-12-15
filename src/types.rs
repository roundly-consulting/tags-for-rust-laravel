//! Tag types (the PHP twin's `TagType`, `TagTypeBuilder` and `TagTypeRegistry`).
//!
//! A type is defined once, in code (`define`) or in `TAGS_TYPES`, then adjusted by any package
//! with `extend` and by the host with `TAGS_OVERRIDES`. The registry builds it on first use, in
//! the PHP order: definition, extensions in registration order, overrides.

use std::collections::{BTreeMap, HashMap};
use std::panic::Location;
use std::sync::{Arc, LazyLock, PoisonError, RwLock};

use laravel::str::Str;
use package_toolkit_for_rust_laravel::translation;
use regex::Regex;
use serde_json::{Map, Value};
use translatable_for_rust_laravel::{Resolve, TranslatableApi, Translations};

use crate::config::{TagsConfig, json_map};
use crate::enums::TypeSource;
use crate::error::TagsError;
use crate::hosts::{HostModel, Hosts, TaggableRef};
use crate::names;

static NAME: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"\A[a-z][a-z0-9_-]{0,30}(?::[a-z][a-z0-9_-]{0,30})?\z").ok());

/// Whether `name` is a valid type name: lowercase letters, digits, `-` and `_`, with one
/// optional package prefix (`events:category`), at most 31 characters per part.
pub fn is_valid_name(name: &str) -> bool {
    NAME.as_ref().is_some_and(|regex| regex.is_match(name))
}

/// A type's label: a translation key or literal, or a locale map.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Label {
    /// A translation key (`tags::types.tag`) or a literal.
    Text(String),
    /// A label per locale.
    Map(Translations),
}

impl From<&str> for Label {
    fn from(label: &str) -> Self {
        Self::Text(label.to_owned())
    }
}

impl From<String> for Label {
    fn from(label: String) -> Self {
        Self::Text(label)
    }
}

impl From<Translations> for Label {
    fn from(label: Translations) -> Self {
        Self::Map(label)
    }
}

impl<const N: usize> From<[(&str, &str); N]> for Label {
    fn from(pairs: [(&str, &str); N]) -> Self {
        Self::Map(Translations::from_pairs(pairs).unwrap_or_default())
    }
}

/// A built tag type: every rule settled.
// One flag per PHP twin option.
#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TagType {
    /// The name.
    pub name: String,
    /// The label.
    pub label: Label,
    /// Whether tags of the type form trees.
    pub hierarchical: bool,
    /// The deepest a tree grows (capped by `TAGS_HIERARCHY_MAX_DEPTH`), `None` for a flat type.
    pub max_depth: Option<i64>,
    /// The depth the definition asked for, before the cap.
    pub declared_max_depth: Option<i64>,
    /// The most tags of the type one record carries, `None` for no limit.
    pub max: Option<i64>,
    /// Whether tags exist only when created on purpose (no creation by name while tagging).
    pub curated: bool,
    /// Whether a rename keeps the slug.
    pub stable_slugs: bool,
    /// Whether tags of the type are never scoped.
    pub global_only: bool,
    /// The morph names of the models the type is limited to (empty: every taggable).
    pub on: Vec<String>,
    /// Whether the JSON API hides the type from readers who can't manage it.
    pub private: bool,
    /// Where the type was defined.
    pub source: TypeSource,
    /// Who defined it (`file.rs:line` for code).
    pub definer: Option<String>,
    /// The adjustments applied after the definition, in order.
    pub applied: Vec<String>,
}

impl TagType {
    /// The label in the current locale.
    pub fn label(&self) -> String {
        self.label_in(&names::current_locale())
    }

    /// The label in `locale`: a map resolves through translatable's chain (else the headline of
    /// the name); a string is translated when it is a key.
    pub fn label_in(&self, locale: &str) -> String {
        match &self.label {
            Label::Map(map) => names::translatable()
                .resolve(map, &Resolve::new().locale(locale))
                .unwrap_or_else(|| headline(&self.name)),
            Label::Text(label) => translation::trans_in(locale, label, &[]),
        }
    }

    /// Whether a record carries at most one tag of the type.
    pub fn is_single(&self) -> bool {
        self.max == Some(1)
    }

    /// Whether the configured depth cap cut the declared depth.
    pub fn is_clamped(&self) -> bool {
        self.hierarchical
            && matches!((self.declared_max_depth, self.max_depth), (Some(declared), Some(max)) if declared > max)
    }

    /// Whether the type may go on a model with the morph name `morph`.
    pub fn allows_morph(&self, morph: &str) -> bool {
        self.on.is_empty() || self.on.iter().any(|allowed| allowed == morph)
    }

    /// Whether the type may go on `taggable`: its model and its own `tag_types()` agree.
    pub fn allows(&self, taggable: &TaggableRef) -> bool {
        self.allows_morph(taggable.morph()) && taggable.types.as_ref().is_none_or(|types| types.contains(&self.name))
    }
}

/// The headline of a type name's last part (`events:due_date` reads `Due Date`).
fn headline(name: &str) -> String {
    name.rsplit(':').next().unwrap_or(name).headline()
}

/// The label a type gets: the given one, a translation key for `tag`, else the headline.
fn normalise_label(name: &str, label: Option<&Label>) -> Result<Label, TagsError> {
    match label {
        None if name == "tag" => Ok(Label::Text("tags::types.tag".to_owned())),
        None => Ok(Label::Text(headline(name))),
        Some(Label::Text(text)) => Ok(Label::Text(text.clone())),
        Some(Label::Map(map)) => {
            let api = names::translatable();
            for locale in map.locales() {
                if api.ensure_locale(locale, false).is_err() {
                    return Err(TagsError::type_rule(name, "label locale keys must be locales"));
                }
            }
            let supported = api.supported();
            let kept: Vec<(&str, &str)> = map
                .iter()
                .filter(|(locale, _)| supported.iter().any(|s| s == locale))
                .collect();
            let kept = Translations::from_pairs(kept).unwrap_or_default();
            Ok(if kept.is_empty() {
                Label::Text(headline(name))
            } else {
                Label::Map(kept)
            })
        }
    }
}

/// The rules of one type, as a definition, extension or override sets them.
#[derive(Debug, Clone)]
pub struct TagTypeBuilder {
    name: String,
    source: TypeSource,
    definer: Option<String>,
    label: Option<Label>,
    hierarchical: Option<bool>,
    max_depth: Option<i64>,
    max: Option<i64>,
    curated: Option<bool>,
    stable_slugs: Option<bool>,
    global_only: Option<bool>,
    on: Vec<String>,
    private: Option<bool>,
    declared_hierarchical: Option<bool>,
    applied: Vec<String>,
}

impl TagTypeBuilder {
    fn new(name: &str, source: TypeSource, definer: Option<String>) -> Self {
        Self {
            name: name.to_owned(),
            source,
            definer,
            label: None,
            hierarchical: None,
            max_depth: None,
            max: None,
            curated: None,
            stable_slugs: None,
            global_only: None,
            on: Vec::new(),
            private: None,
            declared_hierarchical: None,
            applied: Vec::new(),
        }
    }

    /// The type's name.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The label: a translation key, a literal or a locale map.
    #[must_use]
    pub fn label(mut self, label: impl Into<Label>) -> Self {
        self.label = Some(label.into());
        self
    }

    /// Tags form trees, at most `max_depth` levels deep (`None`: the configured cap).
    #[must_use]
    pub const fn hierarchical(mut self, max_depth: Option<i64>) -> Self {
        self.hierarchical = Some(true);
        self.max_depth = max_depth;
        self
    }

    /// Tags have no parents.
    #[must_use]
    pub const fn flat(mut self) -> Self {
        self.hierarchical = Some(false);
        self.max_depth = None;
        self
    }

    /// At most `max` tags of the type per record (`None`: no limit).
    #[must_use]
    pub const fn max(mut self, max: Option<i64>) -> Self {
        self.max = max;
        self
    }

    /// At most one tag of the type per record.
    #[must_use]
    pub const fn single(self) -> Self {
        self.max(Some(1))
    }

    /// No limit per record.
    #[must_use]
    pub const fn unlimited(self) -> Self {
        self.max(None)
    }

    /// Tags exist only when created on purpose: tagging by an unknown name fails.
    #[must_use]
    pub const fn curated(mut self, on: bool) -> Self {
        self.curated = Some(on);
        self
    }

    /// Tagging by an unknown name creates the tag.
    #[must_use]
    pub const fn free_form(self) -> Self {
        self.curated(false)
    }

    /// A rename keeps the slug (curated types only).
    #[must_use]
    pub const fn stable_slugs(mut self, on: bool) -> Self {
        self.stable_slugs = Some(on);
        self
    }

    /// Tags of the type are never scoped.
    #[must_use]
    pub const fn global_only(mut self, on: bool) -> Self {
        self.global_only = Some(on);
        self
    }

    /// Adds models the type is limited to, by morph name or taggable alias.
    #[must_use]
    pub fn on<S: Into<String>>(mut self, models: impl IntoIterator<Item = S>) -> Self {
        for model in models {
            let model = model.into();
            if !self.on.contains(&model) {
                self.on.push(model);
            }
        }
        self
    }

    /// Limits the type to these models only, replacing earlier ones.
    #[must_use]
    pub fn only_on<S: Into<String>>(mut self, models: impl IntoIterator<Item = S>) -> Self {
        self.on.clear();
        self.on(models)
    }

    /// The JSON API hides the type from readers who can't manage it.
    #[must_use]
    pub const fn private(mut self, on: bool) -> Self {
        self.private = Some(on);
        self
    }

    /// Applies a map of rules from configuration (`label`, `hierarchical`, `max_depth`, `max`,
    /// `curated`, `stable_slugs`, `global_only`, `on`, `private`).
    ///
    /// # Errors
    ///
    /// [`TagsError::InvalidTagType`] for an unknown rule or a value of the wrong shape.
    pub fn apply_rules(mut self, rules: &Map<String, Value>, origin: &str) -> Result<Self, TagsError> {
        for (rule, value) in rules {
            self = match rule.as_str() {
                "label" => {
                    let label = label_value(&self.name, value)?;
                    self.label(label)
                }
                "hierarchical" => {
                    if bool_value(&self.name, "hierarchical", value)? {
                        let depth = self.max_depth;
                        self.hierarchical(depth)
                    } else {
                        self.flat()
                    }
                }
                "max_depth" => {
                    self.max_depth = int_value(&self.name, "max_depth", value)?;
                    self
                }
                "max" => {
                    let max = int_value(&self.name, "max", value)?;
                    self.max(max)
                }
                "curated" => {
                    let on = bool_value(&self.name, "curated", value)?;
                    self.curated(on)
                }
                "stable_slugs" => {
                    let on = bool_value(&self.name, "stable_slugs", value)?;
                    self.stable_slugs(on)
                }
                "global_only" => {
                    let on = bool_value(&self.name, "global_only", value)?;
                    self.global_only(on)
                }
                "on" => {
                    let models = model_list(&self.name, value)?;
                    self.only_on(models)
                }
                "private" => {
                    let on = bool_value(&self.name, "private", value)?;
                    self.private(on)
                }
                other => return Err(TagsError::type_rule(&self.name, &format!("unknown rule {other}"))),
            };
        }
        self.applied.push(origin.to_owned());
        Ok(self)
    }

    fn settle_definition(&mut self) {
        self.declared_hierarchical = Some(self.hierarchical.unwrap_or(false));
    }

    fn build(&self, depth_cap: i64, hosts: &Hosts) -> Result<TagType, TagsError> {
        let hierarchical = self.hierarchical.unwrap_or(false);
        if !hierarchical && self.max_depth.is_some() {
            return Err(TagsError::type_rule(&self.name, "max depth on a flat type"));
        }
        if self.max_depth.is_some_and(|depth| depth < 1) {
            return Err(TagsError::type_rule(&self.name, "max depth below 1"));
        }
        if self.max.is_some_and(|max| max < 1) {
            return Err(TagsError::type_rule(&self.name, "max below 1"));
        }
        let curated = self.curated.or(self.declared_hierarchical).unwrap_or(hierarchical);
        let stable_slugs = self.stable_slugs.unwrap_or(false);
        if stable_slugs && !curated {
            return Err(TagsError::type_rule(&self.name, "stable slugs on a free-form type"));
        }
        let mut on = Vec::new();
        for model in &self.on {
            let Some(morph) = hosts.taggable_morph(model) else {
                return Err(TagsError::type_rule(
                    &self.name,
                    &format!("on: {model} is not a taggable model"),
                ));
            };
            if !on.contains(&morph) {
                on.push(morph);
            }
        }
        Ok(TagType {
            name: self.name.clone(),
            label: normalise_label(&self.name, self.label.as_ref())?,
            hierarchical,
            max_depth: hierarchical.then(|| self.max_depth.unwrap_or(depth_cap).min(depth_cap)),
            declared_max_depth: self.max_depth,
            max: self.max,
            curated,
            stable_slugs,
            global_only: self.global_only.unwrap_or(false),
            on,
            private: self.private.unwrap_or(false),
            source: self.source,
            definer: self.definer.clone(),
            applied: self.applied.clone(),
        })
    }
}

fn bool_value(name: &str, rule: &str, value: &Value) -> Result<bool, TagsError> {
    let parsed = match value {
        Value::Bool(flag) => Some(*flag),
        Value::Number(number) => match number.as_i64() {
            Some(1) => Some(true),
            Some(0) => Some(false),
            _ => None,
        },
        Value::String(text) => match text.trim().to_lowercase().as_str() {
            "1" | "true" | "on" | "yes" => Some(true),
            "0" | "false" | "off" | "no" | "" => Some(false),
            _ => None,
        },
        _ => None,
    };
    parsed.ok_or_else(|| TagsError::type_rule(name, &format!("{rule} must be a boolean")))
}

fn int_value(name: &str, rule: &str, value: &Value) -> Result<Option<i64>, TagsError> {
    let error = || TagsError::type_rule(name, &format!("{rule} must be an integer or null"));
    match value {
        Value::Null => Ok(None),
        Value::Number(number) => number.as_i64().map(Some).ok_or_else(error),
        Value::String(text) => {
            let text = names::php_trim(text);
            let digits = text.strip_prefix('-').unwrap_or(text);
            if (1..=9).contains(&digits.len()) && digits.bytes().all(|byte| byte.is_ascii_digit()) {
                text.parse().map(Some).map_err(|_| error())
            } else {
                Err(error())
            }
        }
        _ => Err(error()),
    }
}

fn label_value(name: &str, value: &Value) -> Result<Label, TagsError> {
    match value {
        Value::String(text) => Ok(Label::Text(text.clone())),
        Value::Object(map) => {
            let mut pairs = Vec::new();
            for (locale, text) in map {
                let Value::String(text) = text else {
                    return Err(TagsError::type_rule(name, "label must be a string or a locale map"));
                };
                pairs.push((locale.clone(), text.clone()));
            }
            Translations::from_pairs(pairs)
                .map(Label::Map)
                .map_err(|_| TagsError::type_rule(name, "label locale keys must be locales"))
        }
        _ => Err(TagsError::type_rule(name, "label must be a string or a locale map")),
    }
}

fn model_list(name: &str, value: &Value) -> Result<Vec<String>, TagsError> {
    let error = || TagsError::type_rule(name, "on must be a list of model classes");
    match value {
        Value::String(model) => Ok(vec![model.clone()]),
        Value::Array(models) => models
            .iter()
            .map(|model| model.as_str().map(str::to_owned).ok_or_else(error))
            .collect(),
        _ => Err(error()),
    }
}

/// An adjustment `extend` registers.
type Extension = Arc<dyn Fn(TagTypeBuilder) -> TagTypeBuilder + Send + Sync>;

#[derive(Default)]
struct State {
    definitions: BTreeMap<String, TagTypeBuilder>,
    extensions: HashMap<String, Vec<Extension>>,
    resolved: HashMap<String, Arc<TagType>>,
    hosts: Hosts,
}

/// Every tag type the application knows, and the host models it may tag: one per application,
/// in the container. Hosts reach it through the [`TagsApi`](crate::TagsApi).
#[derive(Default)]
pub struct TagTypeRegistry {
    state: RwLock<State>,
}

impl std::fmt::Debug for TagTypeRegistry {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("TagTypeRegistry")
            .field("names", &self.names())
            .finish_non_exhaustive()
    }
}

/// The caller of a public registry method, as `file.rs:line`.
#[track_caller]
fn caller() -> String {
    let location = Location::caller();
    let file = location.file().rsplit(['/', '\\']).next().unwrap_or(location.file());
    format!("{file}:{}", location.line())
}

impl TagTypeRegistry {
    /// An empty registry.
    pub fn new() -> Self {
        Self::default()
    }

    fn read(&self) -> std::sync::RwLockReadGuard<'_, State> {
        self.state.read().unwrap_or_else(PoisonError::into_inner)
    }

    fn write(&self) -> std::sync::RwLockWriteGuard<'_, State> {
        self.state.write().unwrap_or_else(PoisonError::into_inner)
    }

    /// Defines the type `name` with the rules `rules` sets (the PHP `Tags::define()`).
    ///
    /// # Errors
    ///
    /// [`TagsError::InvalidTagType`] for an invalid name, and [`TagsError::TypeAlreadyDefined`]
    /// when code or `TAGS_TYPES` already defines it.
    #[track_caller]
    pub fn define(&self, name: &str, rules: impl FnOnce(TagTypeBuilder) -> TagTypeBuilder) -> Result<(), TagsError> {
        let definer = caller();
        self.define_as(name, definer, rules)
    }

    pub(crate) fn define_as(
        &self,
        name: &str,
        definer: String,
        rules: impl FnOnce(TagTypeBuilder) -> TagTypeBuilder,
    ) -> Result<(), TagsError> {
        if !is_valid_name(name) {
            return Err(TagsError::invalid_type_name());
        }
        let mut state = self.write();
        if let Some(existing) = state.definitions.get(name) {
            return Err(TagsError::already_defined(
                name,
                existing.definer.as_deref().unwrap_or("unknown"),
                &definer,
            ));
        }
        if configured_types().contains_key(name) {
            return Err(TagsError::already_defined(name, "TAGS_TYPES", &definer));
        }
        let builder = rules(TagTypeBuilder::new(name, TypeSource::Code, Some(definer)));
        state.resolved.remove(name);
        state.definitions.insert(name.to_owned(), builder);
        Ok(())
    }

    /// Adjusts the type `name`, wherever it is defined (the PHP `Tags::extend()`).
    ///
    /// # Errors
    ///
    /// [`TagsError::InvalidTagType`] for an invalid name.
    pub fn extend(
        &self,
        name: &str,
        adjust: impl Fn(TagTypeBuilder) -> TagTypeBuilder + Send + Sync + 'static,
    ) -> Result<(), TagsError> {
        if !is_valid_name(name) {
            return Err(TagsError::invalid_type_name());
        }
        let mut state = self.write();
        state
            .extensions
            .entry(name.to_owned())
            .or_default()
            .push(Arc::new(adjust));
        state.resolved.remove(name);
        Ok(())
    }

    pub(crate) fn register_hosts(&self, scopes: Vec<HostModel>, taggables: Vec<HostModel>) {
        let mut state = self.write();
        state.hosts.scopes.extend(scopes);
        state.hosts.taggables.extend(taggables);
        state.resolved.clear();
    }

    pub(crate) fn hosts(&self) -> Hosts {
        self.read().hosts.clone()
    }

    /// Refuses a record whose model isn't registered with `TagsServiceProvider::taggable::<M>()`:
    /// its hard deletes would leave taggings behind.
    pub(crate) fn ensure_taggable(&self, taggable: &crate::hosts::TaggableRef) -> Result<(), TagsError> {
        if self.read().hosts.taggable_by_morph(taggable.morph()).is_none() {
            return Err(TagsError::UnregisteredModel(taggable.model.clone()));
        }
        Ok(())
    }

    /// The built type `name`.
    ///
    /// # Errors
    ///
    /// [`TagsError::UnknownType`] for an undefined type, and the type's own errors when a rule
    /// is invalid.
    pub fn resolve(&self, name: &str) -> Result<Arc<TagType>, TagsError> {
        if let Some(found) = self.read().resolved.get(name) {
            return Ok(found.clone());
        }
        let built = Arc::new(self.build(name)?);
        self.write().resolved.insert(name.to_owned(), built.clone());
        Ok(built)
    }

    /// The type `name`, `None` when nothing defines it.
    ///
    /// # Errors
    ///
    /// The type's own errors when a rule is invalid.
    pub fn find(&self, name: &str) -> Result<Option<Arc<TagType>>, TagsError> {
        if self.has(name) {
            self.resolve(name).map(Some)
        } else {
            Ok(None)
        }
    }

    /// Whether code, `TAGS_TYPES` or `TAGS_DEFAULT_TYPE` defines `name`.
    pub fn has(&self, name: &str) -> bool {
        self.read().definitions.contains_key(name)
            || configured_types().contains_key(name)
            || TagsConfig::current().default_type().as_deref() == Some(name)
    }

    /// The type plain strings land in, `None` without one.
    ///
    /// # Errors
    ///
    /// As [`resolve`](Self::resolve).
    pub fn default_type(&self) -> Result<Option<Arc<TagType>>, TagsError> {
        match TagsConfig::current().default_type() {
            Some(name) => self.resolve(&name).map(Some),
            None => Ok(None),
        }
    }

    /// Every defined type's name, sorted.
    pub fn names(&self) -> Vec<String> {
        let mut names: Vec<String> = self.read().definitions.keys().cloned().collect();
        names.extend(configured_types().keys().cloned());
        names.extend(TagsConfig::current().default_type());
        names.sort();
        names.dedup();
        names
    }

    /// Every type, by name.
    ///
    /// # Errors
    ///
    /// The first type whose rules are invalid.
    pub fn all(&self) -> Result<Vec<Arc<TagType>>, TagsError> {
        self.names().iter().map(|name| self.resolve(name)).collect()
    }

    /// The names `extend` or `TAGS_OVERRIDES` adjust that nothing defines.
    pub fn orphan_adjustments(&self) -> Vec<String> {
        let mut names: Vec<String> = self.read().extensions.keys().cloned().collect();
        names.extend(configured_overrides().keys().cloned());
        let mut orphans: Vec<String> = names.into_iter().filter(|name| !self.has(name)).collect();
        orphans.sort();
        orphans.dedup();
        orphans
    }

    fn build(&self, name: &str) -> Result<TagType, TagsError> {
        if !is_valid_name(name) || !self.has(name) {
            return Err(TagsError::unknown_type(name));
        }
        let (definition, extensions, hosts) = {
            let state = self.read();
            (
                state.definitions.get(name).cloned(),
                state.extensions.get(name).cloned().unwrap_or_default(),
                state.hosts.clone(),
            )
        };
        let configured = configured_types().get(name).cloned();
        let mut builder = match (definition, configured) {
            (Some(definition), Some(_)) => {
                return Err(TagsError::already_defined(
                    name,
                    definition.definer.as_deref().unwrap_or("unknown"),
                    "TAGS_TYPES",
                ));
            }
            (Some(definition), None) => definition,
            (None, Some(Value::Object(rules))) => {
                TagTypeBuilder::new(name, TypeSource::Config, Some("TAGS_TYPES".to_owned()))
                    .apply_rules(&rules, "config")?
            }
            (None, Some(_)) => return Err(TagsError::type_rule(name, "a tags.types entry must be a map of rules")),
            (None, None) => TagTypeBuilder::new(name, TypeSource::Default, None),
        };
        builder.settle_definition();
        for (index, extension) in extensions.iter().enumerate() {
            builder = extension(builder);
            builder.applied.push(format!("extend #{}", index + 1));
        }
        match configured_overrides().get(name) {
            None => {}
            Some(Value::Object(rules)) => builder = builder.apply_rules(rules, "config overrides")?,
            Some(_) => {
                return Err(TagsError::type_rule(
                    name,
                    "a tags.overrides entry must be a map of rules",
                ));
            }
        }
        builder.build(TagsConfig::current().hierarchy_max_depth, &hosts)
    }
}

fn configured_types() -> Map<String, Value> {
    json_map("tags.types", &TagsConfig::current().types).unwrap_or_default()
}

fn configured_overrides() -> Map<String, Value> {
    json_map("tags.overrides", &TagsConfig::current().overrides).unwrap_or_default()
}

/// Whether the type `name` keeps slugs on rename (false when unknown or outside an application).
pub(crate) async fn stable_slugs(name: &str) -> bool {
    if laravel::context::Context::current().is_none() {
        return false;
    }
    match laravel::resolve::<TagTypeRegistry>().await {
        Ok(registry) => registry
            .find(name)
            .ok()
            .flatten()
            .is_some_and(|tag_type| tag_type.stable_slugs),
        Err(_) => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_follow_the_php_pattern() {
        assert!(is_valid_name("genre"));
        assert!(is_valid_name("events:category"));
        assert!(is_valid_name("a-b_c9"));
        assert!(!is_valid_name("Genre"));
        assert!(!is_valid_name("9genre"));
        assert!(!is_valid_name("a:b:c"));
        assert!(!is_valid_name(&"a".repeat(32)));
        assert!(!is_valid_name("genre\n"));
    }

    #[test]
    fn rule_values_parse_like_php() {
        assert!(bool_value("t", "r", &Value::from("yes")).unwrap());
        assert!(!bool_value("t", "r", &Value::from(0)).unwrap());
        assert!(bool_value("t", "r", &Value::from(2)).is_err());
        assert_eq!(int_value("t", "r", &Value::from(" 12 ")).unwrap(), Some(12));
        assert!(int_value("t", "r", &Value::from("1.5")).is_err());
        assert_eq!(int_value("t", "r", &Value::Null).unwrap(), None);
        assert!(label_value("t", &Value::from(1)).is_err());
        assert_eq!(
            model_list("t", &Value::from("article")).unwrap(),
            vec!["article".to_owned()]
        );
        assert!(model_list("t", &serde_json::json!([1])).is_err());
    }

    #[test]
    fn the_builder_settles_rules() {
        let hosts = Hosts::default();
        let mut builder = TagTypeBuilder::new("genre", TypeSource::Code, None)
            .hierarchical(Some(9))
            .single();
        builder.settle_definition();
        let built = builder.build(5, &hosts).unwrap();
        assert!(built.curated && built.is_single() && built.is_clamped());
        assert_eq!(built.max_depth, Some(5));
        let flat = TagTypeBuilder::new("x", TypeSource::Code, None)
            .flat()
            .stable_slugs(true);
        assert!(flat.build(5, &hosts).is_err());
        let on = TagTypeBuilder::new("x", TypeSource::Code, None).on(["article"]);
        assert!(on.build(5, &hosts).is_err());
        assert_eq!(headline("events:due_date"), "Due Date");
    }
}
