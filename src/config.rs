//! The package settings (`TAGS_*`), the PHP twin's `config/tags.php` and `TagsConfig` readers.

use std::sync::LazyLock;

use laravel::config::Section;
use laravel::context::Context;
use package_toolkit_for_rust_laravel::config::{ConfigError, ensure_one_of};
use regex::Regex;
use serde_json::{Map, Value};

use crate::keys;
use crate::types::is_valid_name;

static IDENTIFIER: LazyLock<Option<Regex>> = LazyLock::new(|| Regex::new(r"^[A-Za-z_][A-Za-z0-9_]{0,62}$").ok());
static SEPARATOR: LazyLock<Option<Regex>> = LazyLock::new(|| Regex::new(r"^[-._~]{1,3}$").ok());
static ALIAS: LazyLock<Option<Regex>> = LazyLock::new(|| Regex::new(r"^[a-z][a-z0-9_]{0,63}$").ok());

fn matches(regex: &LazyLock<Option<Regex>>, value: &str) -> bool {
    regex.as_ref().is_some_and(|regex| regex.is_match(value))
}

/// The package's settings, read from the environment.
///
/// Settings the PHP twin keeps in the config file without an env variable read `TAGS_<KEY>`
/// here (`TAGS_NAMES_MAX_LENGTH` for `tags.names.max_length`); maps are JSON objects
/// (`TAGS_TYPES`, `TAGS_OVERRIDES`, `TAGS_SLUGS_DICTIONARY`) and alias maps are `alias:morph` comma
/// lists (`TAGS_SCOPES=team:team`). Hosts may also change them in code with
/// `config.section_mut::<TagsConfig>()`. Every value is checked when the application boots.
// One flag per PHP twin option.
#[allow(clippy::struct_excessive_bools)]
#[derive(Clone, Debug, Section)]
pub struct TagsConfig {
    /// Run the package migrations (`TAGS_RUN_MIGRATIONS`); off when the host copies them.
    #[env("TAGS_RUN_MIGRATIONS", default = true)]
    pub run_migrations: bool,

    /// The key type of the taggable and scope columns (`TAGS_KEY_TYPE`): `bigint`, `ulid` or
    /// `uuid`. It must name the type the crate was built with (the `ulid-keys` / `uuid-keys`
    /// features), which is the default.
    #[cfg_attr(
        not(any(feature = "ulid-keys", feature = "uuid-keys")),
        env("TAGS_KEY_TYPE", default = "bigint")
    )]
    #[cfg_attr(feature = "ulid-keys", env("TAGS_KEY_TYPE", default = "ulid"))]
    #[cfg_attr(
        all(feature = "uuid-keys", not(feature = "ulid-keys")),
        env("TAGS_KEY_TYPE", default = "uuid")
    )]
    pub key_type: String,

    /// The tags table's own key type (`TAGS_PRIMARY_KEY_TYPE`): `bigint`, `ulid` or `uuid`. It
    /// must name the type the crate was built with (the `ulid-ids` / `uuid-ids` features), which
    /// is the default.
    #[cfg_attr(
        not(any(feature = "ulid-ids", feature = "uuid-ids")),
        env("TAGS_PRIMARY_KEY_TYPE", default = "bigint")
    )]
    #[cfg_attr(feature = "ulid-ids", env("TAGS_PRIMARY_KEY_TYPE", default = "ulid"))]
    #[cfg_attr(
        all(feature = "uuid-ids", not(feature = "ulid-ids")),
        env("TAGS_PRIMARY_KEY_TYPE", default = "uuid")
    )]
    pub primary_key_type: String,

    /// Read an all-key-shaped string as a tag key rather than a name (`TAGS_STRING_KEYS`); only
    /// with uuid or ulid tag keys.
    #[env("TAGS_STRING_KEYS", default = false)]
    pub string_keys: bool,

    /// The tags table (`TAGS_TABLES_TAGS`): fixed at compile time, only `tags`.
    #[env("TAGS_TABLES_TAGS", default = "tags")]
    pub table_tags: String,

    /// The pivot table (`TAGS_TABLES_TAGGABLES`): only `taggables`.
    #[env("TAGS_TABLES_TAGGABLES", default = "taggables")]
    pub table_taggables: String,

    /// The tree-lock table (`TAGS_TABLES_LOCKS`): only `tag_locks`.
    #[env("TAGS_TABLES_LOCKS", default = "tag_locks")]
    pub table_locks: String,

    /// The type plain strings land in (`TAGS_DEFAULT_TYPE`, `tag` when unset). Laravel Rust reads
    /// a blank variable as unset, so "no default type" (PHP's blank value) is an empty string set
    /// in code: `config.section_mut::<TagsConfig>().default_type = String::new()`.
    #[env("TAGS_DEFAULT_TYPE", default = "tag")]
    pub default_type: String,

    /// Types defined in configuration (`TAGS_TYPES`, a JSON object of `name => rules`).
    #[env("TAGS_TYPES", default = "")]
    pub types: String,

    /// Rules laid over any type (`TAGS_OVERRIDES`, a JSON object of `name => rules`).
    #[env("TAGS_OVERRIDES", default = "")]
    pub overrides: String,

    /// The longest tag name (`TAGS_NAMES_MAX_LENGTH`, 1–255).
    #[env("TAGS_NAMES_MAX_LENGTH", default = 64)]
    pub names_max_length: i64,

    /// The longest description per locale (`TAGS_DESCRIPTIONS_MAX_LENGTH`, 1–10000).
    #[env("TAGS_DESCRIPTIONS_MAX_LENGTH", default = 500)]
    pub descriptions_max_length: i64,

    /// The longest slug (`TAGS_SLUGS_MAX_LENGTH`, 1–255).
    #[env("TAGS_SLUGS_MAX_LENGTH", default = 80)]
    pub slugs_max_length: i64,

    /// The slug separator (`TAGS_SLUGS_SEPARATOR`): one to three of `- . _ ~`.
    #[env("TAGS_SLUGS_SEPARATOR", default = "-")]
    pub slugs_separator: String,

    /// Keep non-ASCII letters in slugs (`TAGS_SLUGS_UNICODE`).
    #[env("TAGS_SLUGS_UNICODE", default = false)]
    pub slugs_unicode: bool,

    /// Characters spelled out in slugs (`TAGS_SLUGS_DICTIONARY`, a JSON object).
    #[env(
        "TAGS_SLUGS_DICTIONARY",
        default = r##"{"+":"plus","#":"sharp","&":"and","@":"at"}"##
    )]
    pub slugs_dictionary: String,

    /// The deepest tree any type may grow (`TAGS_HIERARCHY_MAX_DEPTH`, 1–10).
    #[env("TAGS_HIERARCHY_MAX_DEPTH", default = 5)]
    pub hierarchy_max_depth: i64,

    /// Suggestions returned by default (`TAGS_SUGGEST_LIMIT`).
    #[env("TAGS_SUGGEST_LIMIT", default = 10)]
    pub suggest_limit: i64,

    /// The most suggestions a call may ask for (`TAGS_SUGGEST_MAX_LIMIT`, 1–1000).
    #[env("TAGS_SUGGEST_MAX_LIMIT", default = 50)]
    pub suggest_max_limit: i64,

    /// Popular tags returned by default (`TAGS_POPULAR_LIMIT`).
    #[env("TAGS_POPULAR_LIMIT", default = 10)]
    pub popular_limit: i64,

    /// The most popular tags a call may ask for (`TAGS_POPULAR_MAX_LIMIT`, 1–1000).
    #[env("TAGS_POPULAR_MAX_LIMIT", default = 100)]
    pub popular_max_limit: i64,

    /// Scope aliases the API accepts (`TAGS_SCOPES`, `alias:morph` pairs).
    #[env("TAGS_SCOPES", default = "")]
    pub scopes: String,

    /// Taggable aliases the API accepts (`TAGS_TAGGABLES`, `alias:morph` pairs).
    #[env("TAGS_TAGGABLES", default = "")]
    pub taggables: String,

    /// The gate ability that may read a type (`TAGS_ABILITY_VIEW`); blank lets everyone read.
    #[env("TAGS_ABILITY_VIEW", default = "")]
    pub ability_view: String,

    /// The gate ability that manages a type's tags (`TAGS_ABILITY_MANAGE`).
    #[env("TAGS_ABILITY_MANAGE", default = "tags.manage")]
    pub ability_manage: String,

    /// The gate ability that may use a scope (`TAGS_ABILITY_SCOPE`).
    #[env("TAGS_ABILITY_SCOPE", default = "tags.scope")]
    pub ability_scope: String,

    /// Serve the JSON API (`TAGS_ROUTES`).
    #[env("TAGS_ROUTES", default = false)]
    pub routes_enabled: bool,

    /// The API's URL prefix (`TAGS_ROUTES_PREFIX`).
    #[env("TAGS_ROUTES_PREFIX", default = "api")]
    pub routes_prefix: String,

    /// Put the API behind Laravel's `Authenticate` middleware (`TAGS_ROUTES_AUTH`), the PHP
    /// default middleware list's `auth`.
    #[env("TAGS_ROUTES_AUTH", default = true)]
    pub routes_auth: bool,

    /// Requests per minute per user or IP (`TAGS_ROUTES_RATE_LIMIT`, 1–100000).
    #[env("TAGS_ROUTES_RATE_LIMIT", default = 120)]
    pub rate_limit: i64,

    /// Suggest requests per minute per user or IP (`TAGS_ROUTES_SUGGEST_RATE_LIMIT`, 1–100000).
    #[env("TAGS_ROUTES_SUGGEST_RATE_LIMIT", default = 120)]
    pub suggest_rate_limit: i64,

    /// The largest page a list request may ask for (`TAGS_ROUTES_MAX_PER_PAGE`, 1–1000).
    #[env("TAGS_ROUTES_MAX_PER_PAGE", default = 100)]
    pub max_per_page: i64,

    /// The most tags a `?tree=1` response holds (`TAGS_ROUTES_MAX_TREE_NODES`, 1–100000).
    #[env("TAGS_ROUTES_MAX_TREE_NODES", default = 1000)]
    pub max_tree_nodes: i64,
}

fn ranged(key: &str, value: i64, min: i64, max: i64) -> Result<(), ConfigError> {
    if value < min || value > max {
        return Err(ConfigError::invalid(
            key,
            value,
            format!("expected an integer from {min} to {max}"),
        ));
    }
    Ok(())
}

/// A key setting: PHP's spellings (`KeyType::fromConfig`, case-insensitive and trimmed) of the type
/// this build stores.
fn key_setting(key: &str, value: &str, stored: &str, features: &str) -> Result<(), ConfigError> {
    let named = value.trim().to_ascii_lowercase();
    ensure_one_of(key, &named, &["bigint", "ulid", "uuid"])?;
    if named != stored {
        return Err(ConfigError::invalid(
            key,
            value,
            format!("expected {stored}, the type this build stores (enable the {features} feature for another)"),
        ));
    }
    Ok(())
}

fn fixed_table(key: &str, value: &str, expected: &str) -> Result<(), ConfigError> {
    if !matches(&IDENTIFIER, value) {
        return Err(ConfigError::invalid(
            key,
            value,
            "expected a table name of letters, digits and underscores",
        ));
    }
    if value != expected {
        return Err(ConfigError::invalid(
            key,
            value,
            format!("expected {expected} (table names are fixed at compile time in Laravel Rust)"),
        ));
    }
    Ok(())
}

/// A JSON object setting, empty when blank.
pub(crate) fn json_map(key: &str, raw: &str) -> Result<Map<String, Value>, ConfigError> {
    if raw.trim().is_empty() {
        return Ok(Map::new());
    }
    match serde_json::from_str::<Value>(raw) {
        Ok(Value::Object(map)) => Ok(map),
        Ok(Value::Null) => Ok(Map::new()),
        _ => Err(ConfigError::invalid(
            key,
            raw,
            "expected a JSON object (a map keyed by name)",
        )),
    }
}

/// An `alias:morph` comma list.
pub(crate) fn alias_map(key: &str, raw: &str) -> Result<Vec<(String, String)>, ConfigError> {
    let mut map: Vec<(String, String)> = Vec::new();
    for entry in raw.split(',').map(str::trim).filter(|entry| !entry.is_empty()) {
        let Some((alias, morph)) = entry.split_once(':') else {
            return Err(ConfigError::invalid(
                key,
                raw,
                "expected a map of snake_case alias => model (alias:morph)",
            ));
        };
        let (alias, morph) = (alias.trim(), morph.trim());
        if !matches(&ALIAS, alias) || morph.is_empty() {
            return Err(ConfigError::invalid(
                key,
                raw,
                "expected a map of snake_case alias => model (alias:morph)",
            ));
        }
        map.retain(|(known, _)| known != alias);
        map.push((alias.to_owned(), morph.to_owned()));
    }
    Ok(map)
}

impl TagsConfig {
    /// The settings of the running application. Outside an application (or before it is
    /// configured) the defaults, so a read never panics.
    pub fn current() -> Self {
        Context::current()
            .and_then(|_| laravel::config().get::<Self>().cloned())
            .unwrap_or_else(Self::defaults)
    }

    /// The defaults.
    pub fn defaults() -> Self {
        Self {
            run_migrations: true,
            key_type: keys::host_key_type().to_owned(),
            primary_key_type: keys::primary_key_type().to_owned(),
            string_keys: false,
            table_tags: "tags".to_owned(),
            table_taggables: "taggables".to_owned(),
            table_locks: "tag_locks".to_owned(),
            default_type: "tag".to_owned(),
            types: String::new(),
            overrides: String::new(),
            names_max_length: 64,
            descriptions_max_length: 500,
            slugs_max_length: 80,
            slugs_separator: "-".to_owned(),
            slugs_unicode: false,
            slugs_dictionary: r##"{"+":"plus","#":"sharp","&":"and","@":"at"}"##.to_owned(),
            hierarchy_max_depth: 5,
            suggest_limit: 10,
            suggest_max_limit: 50,
            popular_limit: 10,
            popular_max_limit: 100,
            scopes: String::new(),
            taggables: String::new(),
            ability_view: String::new(),
            ability_manage: "tags.manage".to_owned(),
            ability_scope: "tags.scope".to_owned(),
            routes_enabled: false,
            routes_prefix: "api".to_owned(),
            routes_auth: true,
            rate_limit: 120,
            suggest_rate_limit: 120,
            max_per_page: 100,
            max_tree_nodes: 1000,
        }
    }

    /// Checks every setting, with the PHP twin's rules.
    ///
    /// # Errors
    ///
    /// The first invalid setting.
    pub fn validate(&self) -> Result<(), ConfigError> {
        key_setting(
            "tags.key_type",
            &self.key_type,
            keys::host_key_type(),
            "`ulid-keys` or `uuid-keys`",
        )?;
        key_setting(
            "tags.primary_key_type",
            &self.primary_key_type,
            keys::primary_key_type(),
            "`ulid-ids` or `uuid-ids`",
        )?;
        fixed_table("tags.tables.tags", &self.table_tags, "tags")?;
        fixed_table("tags.tables.taggables", &self.table_taggables, "taggables")?;
        fixed_table("tags.tables.locks", &self.table_locks, "tag_locks")?;
        if let Some(default) = self.default_type()
            && !is_valid_name(&default)
        {
            return Err(ConfigError::invalid(
                "tags.default_type",
                &self.default_type,
                "expected a tag type name, or blank for none",
            ));
        }
        json_map("tags.types", &self.types)?;
        json_map("tags.overrides", &self.overrides)?;
        self.slug_dictionary()?;
        ranged("tags.names.max_length", self.names_max_length, 1, 255)?;
        ranged("tags.descriptions.max_length", self.descriptions_max_length, 1, 10_000)?;
        ranged("tags.slugs.max_length", self.slugs_max_length, 1, 255)?;
        if !matches(&SEPARATOR, &self.slugs_separator) {
            return Err(ConfigError::invalid(
                "tags.slugs.separator",
                &self.slugs_separator,
                "expected one to three of - . _ ~",
            ));
        }
        ranged("tags.hierarchy.max_depth", self.hierarchy_max_depth, 1, 10)?;
        ranged("tags.suggest.max_limit", self.suggest_max_limit, 1, 1000)?;
        ranged("tags.suggest.limit", self.suggest_limit, 1, self.suggest_max_limit)?;
        ranged("tags.popular.max_limit", self.popular_max_limit, 1, 1000)?;
        ranged("tags.popular.limit", self.popular_limit, 1, self.popular_max_limit)?;
        alias_map("tags.scopes", &self.scopes)?;
        alias_map("tags.taggables", &self.taggables)?;
        if self.ability_manage.trim().is_empty() {
            return Err(ConfigError::invalid(
                "tags.authorization.abilities.manage",
                "",
                "expected a gate ability name",
            ));
        }
        if self.ability_scope.trim().is_empty() {
            return Err(ConfigError::invalid(
                "tags.authorization.abilities.scope",
                "",
                "expected a gate ability name",
            ));
        }
        ranged("tags.routes.rate_limit", self.rate_limit, 1, 100_000)?;
        ranged("tags.routes.suggest_rate_limit", self.suggest_rate_limit, 1, 100_000)?;
        ranged("tags.routes.max_per_page", self.max_per_page, 1, 1000)?;
        ranged("tags.routes.max_tree_nodes", self.max_tree_nodes, 1, 100_000)?;
        Ok(())
    }

    /// The default type, `None` when blank.
    pub fn default_type(&self) -> Option<String> {
        let trimmed = self.default_type.trim();
        (!trimmed.is_empty()).then(|| self.default_type.clone())
    }

    /// Whether all-key-shaped strings name keys: only with string tag keys.
    pub fn string_keys(&self) -> bool {
        self.string_keys && keys::primary_key_type() != "bigint"
    }

    /// The slug dictionary, in its configured order.
    ///
    /// # Errors
    ///
    /// When it isn't a map of non-empty character => word.
    pub fn slug_dictionary(&self) -> Result<Vec<(String, String)>, ConfigError> {
        let map = json_map("tags.slugs.dictionary", &self.slugs_dictionary)?;
        let mut dictionary = Vec::new();
        for (from, to) in map {
            let Value::String(to) = to else {
                return Err(ConfigError::invalid(
                    "tags.slugs.dictionary",
                    &self.slugs_dictionary,
                    "expected a map of character => word",
                ));
            };
            if from.is_empty() {
                return Err(ConfigError::invalid(
                    "tags.slugs.dictionary",
                    &self.slugs_dictionary,
                    "expected a map of character => word",
                ));
            }
            dictionary.push((from, to));
        }
        Ok(dictionary)
    }

    /// The scope aliases (`alias => morph`).
    pub fn scope_aliases(&self) -> Vec<(String, String)> {
        alias_map("tags.scopes", &self.scopes).unwrap_or_default()
    }

    /// The taggable aliases (`alias => morph`).
    pub fn taggable_aliases(&self) -> Vec<(String, String)> {
        alias_map("tags.taggables", &self.taggables).unwrap_or_default()
    }

    /// The view ability, `None` when blank.
    pub fn view_ability(&self) -> Option<&str> {
        let trimmed = self.ability_view.trim();
        (!trimmed.is_empty()).then_some(self.ability_view.as_str())
    }

    /// The API's URL prefix without surrounding slashes.
    pub fn routes_prefix(&self) -> &str {
        self.routes_prefix.trim_matches('/')
    }

    /// The length settings as `usize`.
    pub(crate) fn name_max(&self) -> usize {
        usize::try_from(self.names_max_length).unwrap_or(64)
    }

    pub(crate) fn description_max(&self) -> usize {
        usize::try_from(self.descriptions_max_length).unwrap_or(500)
    }

    pub(crate) fn slug_max(&self) -> usize {
        usize::try_from(self.slugs_max_length).unwrap_or(80)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_defaults_pass() {
        TagsConfig::defaults().validate().unwrap();
        assert_eq!(TagsConfig::defaults().slug_dictionary().unwrap().len(), 4);
    }

    #[test]
    fn alias_lists_parse() {
        assert_eq!(
            alias_map("k", "team:team, org:organisation").unwrap(),
            vec![
                ("team".to_owned(), "team".to_owned()),
                ("org".to_owned(), "organisation".to_owned())
            ]
        );
        assert!(alias_map("k", "Team:team").is_err());
        assert!(alias_map("k", "team").is_err());
    }

    #[test]
    fn the_key_types_take_the_php_spellings_of_the_builds_types() {
        for (stored, set) in [
            (
                keys::host_key_type(),
                (|config: &mut TagsConfig, value: String| config.key_type = value) as fn(&mut TagsConfig, String),
            ),
            (keys::primary_key_type(), |config: &mut TagsConfig, value: String| {
                config.primary_key_type = value;
            }),
        ] {
            for spelling in [stored.to_owned(), stored.to_uppercase(), format!(" {stored} ")] {
                let mut config = TagsConfig::defaults();
                set(&mut config, spelling.clone());
                assert!(config.validate().is_ok(), "{spelling}");
            }
            let other = if stored == "uuid" { "ulid" } else { "uuid" };
            let mut config = TagsConfig::defaults();
            set(&mut config, other.to_owned());
            let error = config
                .validate()
                .err()
                .map_or_else(String::new, |error| error.to_string());
            assert!(error.contains("feature"), "{error}");
        }
    }

    #[test]
    fn bad_settings_fail() {
        let mut config = TagsConfig::defaults();
        config.slugs_separator = "/".to_owned();
        assert!(config.validate().is_err());
        let mut config = TagsConfig::defaults();
        config.table_tags = "labels".to_owned();
        assert!(config.validate().is_err());
        let mut config = TagsConfig::defaults();
        config.types = "[1]".to_owned();
        assert!(config.validate().is_err());
        let mut config = TagsConfig::defaults();
        config.default_type = "Not A Type".to_owned();
        assert!(config.validate().is_err());
        let mut config = TagsConfig::defaults();
        config.suggest_limit = 51;
        assert!(config.validate().is_err());
        let mut config = TagsConfig::defaults();
        config.slugs_dictionary = r#"{"+":1}"#.to_owned();
        assert!(config.validate().is_err());
    }
}
