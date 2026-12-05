//! The package's errors (the PHP `TagsException` family): each carries the PHP error code, HTTP
//! status and translated message.

use std::fmt;

use package_toolkit_for_rust_laravel::config::ConfigError;
use package_toolkit_for_rust_laravel::translation;

use crate::NAMESPACE;

/// A translated message: its key under `tags::` and its replacements, translated when shown (the
/// PHP `Messages::get` / `Messages::choice`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Message {
    /// The key, such as `messages.invalid.color`.
    pub key: &'static str,
    /// The replacements.
    pub replace: Vec<(&'static str, String)>,
    /// The count of a pluralised line.
    pub count: Option<i64>,
}

impl Message {
    /// A message without replacements.
    pub const fn new(key: &'static str) -> Self {
        Self {
            key,
            replace: Vec::new(),
            count: None,
        }
    }

    /// A message with replacements.
    pub fn with(key: &'static str, replace: &[(&'static str, &str)]) -> Self {
        Self {
            key,
            replace: replace
                .iter()
                .map(|(name, value)| (*name, (*value).to_owned()))
                .collect(),
            count: None,
        }
    }

    /// A pluralised message.
    pub fn choice(key: &'static str, count: i64, replace: &[(&'static str, &str)]) -> Self {
        Self {
            count: Some(count),
            ..Self::with(key, replace)
        }
    }

    /// The message in the current locale.
    pub fn text(&self) -> String {
        let key = format!("{NAMESPACE}::{}", self.key);
        let replace: Vec<(&str, &str)> = self
            .replace
            .iter()
            .map(|(name, value)| (*name, value.as_str()))
            .collect();
        match self.count {
            Some(count) => translation::choice(&key, count, &replace),
            None => translation::trans_with(&key, &replace),
        }
    }
}

impl fmt::Display for Message {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.text())
    }
}

/// Everything the package can fail with.
#[derive(Debug, Clone, thiserror::Error, laravel::errors::Status)]
pub enum TagsError {
    /// A slug is taken (the PHP `DuplicateTagException`, `duplicate_tag`).
    #[error("{0}")]
    #[status(409)]
    Duplicate(Message),

    /// An invalid name, colour, icon, description, slug or position (`invalid_tag`).
    #[error("{0}")]
    #[status(422)]
    InvalidTag(Message),

    /// A tree rule refused a write (`invalid_hierarchy`).
    #[error("{0}")]
    #[status(422)]
    InvalidHierarchy(Message),

    /// A merge rule refused a merge (`invalid_merge`).
    #[error("{0}")]
    #[status(422)]
    InvalidMerge(Message),

    /// A type definition is invalid (`invalid_tag_type`).
    #[error("{0}")]
    #[status(500)]
    InvalidTagType(Message),

    /// A delete or merge found children (`tag_has_children`).
    #[error("{0}")]
    #[status(409)]
    HasChildren(Message),

    /// A record would carry more tags of a type than it allows (`tag_limit_exceeded`).
    #[error("{0}")]
    #[status(422)]
    LimitExceeded(Message),

    /// No such tag (`tag_not_found`). A `generic` one shows clients the generic message.
    #[error("{message}")]
    #[status(422)]
    NotFound {
        /// The message.
        message: Message,
        /// Whether clients see only the generic message.
        generic: bool,
    },

    /// A key names no tag (the PHP `UnknownTagKeyException`, `tag_not_found`).
    #[error("{}", Message::with("messages.tag_not_found_key", &[("key", .0)]))]
    #[status(422)]
    UnknownTagKey(String),

    /// The tag lives in another scope (`tag_not_found` for clients).
    #[error("{0}")]
    #[status(422)]
    ScopeMismatch(Message),

    /// A type is defined twice (`type_already_defined`).
    #[error("{0}")]
    #[status(500)]
    TypeAlreadyDefined(Message),

    /// A tag of another type was given (`tag_type_mismatch`).
    #[error("{0}")]
    #[status(422)]
    TypeMismatch(Message),

    /// A type isn't allowed on the record (`tag_type_not_allowed`).
    #[error("{0}")]
    #[status(422)]
    TypeNotAllowed(Message),

    /// An unknown or dangling morph alias (`unknown_alias`).
    #[error("{0}")]
    #[status(422)]
    UnknownAlias(Message),

    /// An unknown type, or a string with no default type (`unknown_tag_type` / `type_required`).
    #[error("{message}")]
    #[status(422)]
    UnknownType {
        /// The message.
        message: Message,
        /// Whether a type was required (no default type).
        required: bool,
    },

    /// The record isn't saved (`unsaved_taggable`).
    #[error("{0}")]
    #[status(500)]
    UnsavedTaggable(Message),

    /// A model's key doesn't fit `TAGS_KEY_TYPE` (the PHP `InvalidTagsConfigurationException`).
    #[error("{0}")]
    #[status(500)]
    KeyTypeMismatch(Message),

    /// A host model isn't registered with the provider (`taggable::<M>()` / `scope::<M>()`).
    #[error(
        "The model [{0}] is not registered with TagsServiceProvider: add .taggable::<M>(alias) or .scope::<M>(alias)."
    )]
    #[status(500)]
    UnregisteredModel(String),

    /// An argument no call can make work, such as a too long scope reference (the PHP
    /// `InvalidArgumentException`).
    #[error("{0}")]
    #[status(500)]
    InvalidArgument(String),

    /// The configuration is invalid.
    #[error("{0}")]
    #[status(500)]
    InvalidConfiguration(ConfigError),

    /// A database or framework failure.
    #[error("{0}")]
    #[status(500)]
    Framework(laravel::Error),
}

impl From<laravel::Error> for TagsError {
    fn from(error: laravel::Error) -> Self {
        Self::lift(error)
    }
}

impl From<ConfigError> for TagsError {
    fn from(error: ConfigError) -> Self {
        Self::InvalidConfiguration(error)
    }
}

impl TagsError {
    /// The error as it is, when a framework error wraps one.
    pub fn lift(error: laravel::Error) -> Self {
        error.downcast_ref::<Self>().cloned().unwrap_or(Self::Framework(error))
    }

    /// The PHP `errorCode()`.
    pub fn error_code(&self) -> &'static str {
        match self {
            Self::Duplicate(_) => "duplicate_tag",
            Self::InvalidTag(_) => "invalid_tag",
            Self::InvalidHierarchy(_) => "invalid_hierarchy",
            Self::InvalidMerge(_) => "invalid_merge",
            Self::InvalidTagType(_) => "invalid_tag_type",
            Self::HasChildren(_) => "tag_has_children",
            Self::LimitExceeded(_) => "tag_limit_exceeded",
            Self::NotFound { .. } | Self::UnknownTagKey(_) | Self::ScopeMismatch(_) => "tag_not_found",
            Self::TypeAlreadyDefined(_) => "type_already_defined",
            Self::TypeMismatch(_) => "tag_type_mismatch",
            Self::TypeNotAllowed(_) => "tag_type_not_allowed",
            Self::UnknownAlias(_) => "unknown_alias",
            Self::UnknownType { required: true, .. } => "type_required",
            Self::UnknownType { .. } => "unknown_tag_type",
            Self::UnsavedTaggable(_) => "unsaved_taggable",
            Self::KeyTypeMismatch(_) | Self::UnregisteredModel(_) | Self::InvalidConfiguration(_) => {
                "invalid_configuration"
            }
            Self::InvalidArgument(_) => "invalid_argument",
            Self::Framework(_) => "server_error",
        }
    }

    /// The PHP `status()`.
    pub fn status(&self) -> u16 {
        match self {
            Self::Duplicate(_) | Self::HasChildren(_) => 409,
            Self::InvalidTagType(_)
            | Self::TypeAlreadyDefined(_)
            | Self::UnsavedTaggable(_)
            | Self::KeyTypeMismatch(_)
            | Self::UnregisteredModel(_)
            | Self::InvalidConfiguration(_)
            | Self::InvalidArgument(_)
            | Self::Framework(_) => 500,
            _ => 422,
        }
    }

    /// Whether the error means "no such thing" (the PHP `isNotFound()`).
    pub fn is_not_found(&self) -> bool {
        matches!(
            self,
            Self::NotFound { .. }
                | Self::UnknownTagKey(_)
                | Self::ScopeMismatch(_)
                | Self::UnknownType { required: false, .. }
        )
    }

    /// What a client may see (the PHP `clientMessage()`): a key or scope miss reads as the
    /// generic "does not exist".
    pub fn client_message(&self) -> String {
        match self {
            Self::NotFound { generic: true, .. } | Self::UnknownTagKey(_) | Self::ScopeMismatch(_) => {
                Message::new("messages.tag_not_found").text()
            }
            other => other.to_string(),
        }
    }

    // Constructors with the PHP factory names.

    pub(crate) fn duplicate(slug: &str, locale: Option<&str>) -> Self {
        Self::Duplicate(match locale {
            Some(locale) => Message::with("messages.duplicate_locale", &[("slug", slug), ("locale", locale)]),
            None => Message::with("messages.duplicate", &[("slug", slug)]),
        })
    }

    pub(crate) fn duplicate_trashed(slug: &str, locale: &str) -> Self {
        Self::Duplicate(Message::with(
            "messages.duplicate_trashed",
            &[("slug", slug), ("locale", locale)],
        ))
    }

    pub(crate) fn duplicate_generic() -> Self {
        Self::Duplicate(Message::new("messages.duplicate_generic"))
    }

    pub(crate) fn invalid(key: &'static str) -> Self {
        Self::InvalidTag(Message::new(key))
    }

    pub(crate) fn invalid_with(key: &'static str, replace: &[(&'static str, &str)]) -> Self {
        Self::InvalidTag(Message::with(key, replace))
    }

    pub(crate) fn invalid_position() -> Self {
        Self::invalid_with(
            "messages.invalid.position",
            &[("max", &crate::names::MAX_POSITION.to_string())],
        )
    }

    pub(crate) fn hierarchy(key: &'static str) -> Self {
        Self::InvalidHierarchy(Message::new(key))
    }

    pub(crate) fn too_deep(max: i64) -> Self {
        Self::InvalidHierarchy(Message::choice(
            "messages.hierarchy.too_deep",
            max,
            &[("max", &max.to_string())],
        ))
    }

    pub(crate) fn flat_type(name: &str) -> Self {
        Self::InvalidHierarchy(Message::with("messages.hierarchy.flat_type", &[("type", name)]))
    }

    pub(crate) fn merge(key: &'static str) -> Self {
        Self::InvalidMerge(Message::new(key))
    }

    pub(crate) fn type_rule(name: &str, rule: &str) -> Self {
        Self::InvalidTagType(Message::with(
            "messages.invalid_type.rule",
            &[("type", name), ("rule", rule)],
        ))
    }

    pub(crate) fn invalid_type_name() -> Self {
        Self::InvalidTagType(Message::new("messages.invalid_type.name"))
    }

    pub(crate) fn has_children(slug: &str) -> Self {
        Self::HasChildren(Message::with("messages.has_children", &[("tag", slug)]))
    }

    pub(crate) fn has_children_merge(slug: &str) -> Self {
        Self::HasChildren(Message::with("messages.has_children_merge", &[("tag", slug)]))
    }

    pub(crate) fn limit_exceeded(name: &str, max: i64) -> Self {
        Self::LimitExceeded(Message::choice(
            "messages.limit_exceeded",
            max,
            &[("type", name), ("max", &max.to_string())],
        ))
    }

    /// The generic "does not exist".
    pub(crate) fn not_found_generic() -> Self {
        Self::NotFound {
            message: Message::new("messages.tag_not_found"),
            generic: true,
        }
    }

    /// No such tag.
    pub fn not_found() -> Self {
        Self::NotFound {
            message: Message::new("messages.tag_not_found"),
            generic: false,
        }
    }

    pub(crate) fn not_found_key(key: &str) -> Self {
        Self::NotFound {
            message: Message::with("messages.tag_not_found_key", &[("key", key)]),
            generic: true,
        }
    }

    pub(crate) fn not_found_name(name: &str, tag_type: &str) -> Self {
        Self::NotFound {
            message: Message::with("messages.tag_not_found_name", &[("name", name), ("type", tag_type)]),
            generic: false,
        }
    }

    pub(crate) fn trashed() -> Self {
        Self::NotFound {
            message: Message::new("messages.tag_trashed"),
            generic: false,
        }
    }

    pub(crate) fn scope_mismatch(slug: &str) -> Self {
        Self::ScopeMismatch(Message::with("messages.scope_mismatch", &[("tag", slug)]))
    }

    pub(crate) fn scope_mismatch_write(slug: &str) -> Self {
        Self::ScopeMismatch(Message::with("messages.scope_mismatch_write", &[("tag", slug)]))
    }

    pub(crate) fn scope_mismatch_read(slug: &str) -> Self {
        Self::ScopeMismatch(Message::with("messages.scope_mismatch_read", &[("tag", slug)]))
    }

    pub(crate) fn already_defined(name: &str, first: &str, second: &str) -> Self {
        Self::TypeAlreadyDefined(Message::with(
            "messages.type_already_defined",
            &[
                ("type", name),
                ("first", first),
                ("second", second),
                ("extend", "tags().extend()"),
                ("overrides", "TAGS_OVERRIDES"),
            ],
        ))
    }

    pub(crate) fn type_mismatch(expected: &str, actual: &str) -> Self {
        Self::TypeMismatch(Message::with(
            "messages.type_mismatch",
            &[("expected", expected), ("actual", actual)],
        ))
    }

    pub(crate) fn type_not_allowed(name: &str, model: &str) -> Self {
        Self::TypeNotAllowed(Message::with(
            "messages.type_not_allowed",
            &[("type", name), ("model", model)],
        ))
    }

    pub(crate) fn unknown_alias(kind: &str) -> Self {
        Self::UnknownAlias(Message::with("messages.unknown_alias", &[("kind", kind)]))
    }

    pub(crate) fn alias_missing(kind: &str) -> Self {
        Self::UnknownAlias(Message::with("messages.unknown_alias_missing", &[("kind", kind)]))
    }

    pub(crate) fn unknown_type(name: &str) -> Self {
        Self::UnknownType {
            message: if crate::types::is_valid_name(name) {
                Message::with("messages.unknown_type", &[("type", name)])
            } else {
                Message::new("messages.unknown_type_unnamed")
            },
            required: false,
        }
    }

    pub(crate) fn type_required() -> Self {
        Self::UnknownType {
            message: Message::new("messages.type_required"),
            required: true,
        }
    }

    pub(crate) fn unsaved(model: &str) -> Self {
        Self::UnsavedTaggable(Message::with("messages.unsaved_taggable", &[("model", model)]))
    }

    pub(crate) fn key_type_mismatch(model: &str) -> Self {
        Self::KeyTypeMismatch(Message::with("messages.config.key_type_mismatch", &[("model", model)]))
    }
}

/// The package error as a framework error, unwrapping a framework error it wrapped.
pub(crate) fn framework(error: TagsError) -> laravel::Error {
    match error {
        TagsError::Framework(inner) => inner,
        other => laravel::Error::from(other),
    }
}
