//! The package's inputs and results (the PHP twin's data transfer objects).

use serde::Serialize;
use serde_json::Value;
use translatable_for_rust_laravel::Translations;

use crate::enums::FindingSeverity;
use crate::hosts::TaggableRef;
use crate::keys::TagKey;
use crate::models::Tag;

/// Text in the current locale, or a value per locale (the PHP `string|array`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Localized {
    /// A plain string: the current locale's value.
    Text(String),
    /// A value per locale, in order; `None` clears the locale where clearing applies.
    Map(Vec<(String, Option<String>)>),
}

impl Localized {
    /// A locale map from `(locale, value)` pairs.
    pub fn map<K: Into<String>, V: Into<String>>(pairs: impl IntoIterator<Item = (K, V)>) -> Self {
        Self::Map(
            pairs
                .into_iter()
                .map(|(locale, value)| (locale.into(), Some(value.into())))
                .collect(),
        )
    }

    /// Whether the input is an empty map.
    pub fn is_empty_map(&self) -> bool {
        matches!(self, Self::Map(pairs) if pairs.is_empty())
    }

    /// JSON request input: a string, or an object of strings (other values read as `None`).
    pub fn from_json(value: &Value) -> Option<Self> {
        match value {
            Value::String(text) => Some(Self::Text(text.clone())),
            Value::Object(map) => Some(Self::Map(
                map.iter()
                    .map(|(locale, value)| (locale.clone(), value.as_str().map(str::to_owned)))
                    .collect(),
            )),
            _ => None,
        }
    }
}

impl From<&str> for Localized {
    fn from(text: &str) -> Self {
        Self::Text(text.to_owned())
    }
}

impl From<String> for Localized {
    fn from(text: String) -> Self {
        Self::Text(text)
    }
}

impl From<&String> for Localized {
    fn from(text: &String) -> Self {
        Self::Text(text.clone())
    }
}

impl<const N: usize> From<[(&str, &str); N]> for Localized {
    fn from(pairs: [(&str, &str); N]) -> Self {
        Self::map(pairs)
    }
}

impl From<Vec<(String, String)>> for Localized {
    fn from(pairs: Vec<(String, String)>) -> Self {
        Self::map(pairs)
    }
}

impl From<&Translations> for Localized {
    fn from(map: &Translations) -> Self {
        Self::map(map.iter().map(|(locale, value)| (locale.to_owned(), value.to_owned())))
    }
}

impl From<Translations> for Localized {
    fn from(map: Translations) -> Self {
        Self::from(&map)
    }
}

/// One tag as an input: a model, a key, or a name (the PHP `Tag|TagKey|int|string`).
#[derive(Debug, Clone, PartialEq)]
pub enum TagInput {
    /// A tag model.
    Tag(Box<Tag>),
    /// A key, never read as a name.
    Key(TagKey),
    /// A name in the current locale (or, with `TAGS_STRING_KEYS`, a key-shaped string).
    Name(String),
}

impl TagInput {
    /// The input as it is meant: a key-shaped string reads as a key with `TAGS_STRING_KEYS`
    /// (the PHP `TagInputs::normalize`).
    pub(crate) fn normalized(self) -> Self {
        match self {
            Self::Name(name)
                if crate::keys::is_tag_key(&name) && crate::config::TagsConfig::current().string_keys() =>
            {
                Self::Key(TagKey(name))
            }
            other => other,
        }
    }
}

impl From<Tag> for TagInput {
    fn from(tag: Tag) -> Self {
        Self::Tag(Box::new(tag))
    }
}

impl From<&Tag> for TagInput {
    fn from(tag: &Tag) -> Self {
        Self::Tag(Box::new(tag.clone()))
    }
}

impl From<TagKey> for TagInput {
    fn from(key: TagKey) -> Self {
        Self::Key(key)
    }
}

impl From<i64> for TagInput {
    fn from(key: i64) -> Self {
        Self::Key(TagKey::of(key))
    }
}

/// A ULID or UUID tag key (the `ulid-ids` / `uuid-ids` builds).
#[cfg(any(feature = "ulid-ids", feature = "uuid-ids"))]
impl From<crate::keys::TagId> for TagInput {
    fn from(key: crate::keys::TagId) -> Self {
        Self::Key(TagKey::of(key))
    }
}

impl From<&str> for TagInput {
    fn from(name: &str) -> Self {
        Self::Name(name.to_owned())
    }
}

impl From<String> for TagInput {
    fn from(name: String) -> Self {
        Self::Name(name)
    }
}

impl From<&String> for TagInput {
    fn from(name: &String) -> Self {
        Self::Name(name.clone())
    }
}

/// Tags to attach, detach, sync or match: one or many inputs (the PHP `TagSelection`).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct TagSelection {
    /// The inputs, in order.
    pub tags: Vec<TagInput>,
}

impl TagSelection {
    /// A selection of `tags`.
    pub fn of<T: Into<TagInput>>(tags: impl IntoIterator<Item = T>) -> Self {
        Self {
            tags: tags.into_iter().map(Into::into).collect(),
        }
    }

    /// Whether nothing is selected.
    pub fn is_empty(&self) -> bool {
        self.tags.is_empty()
    }
}

impl<T: Into<TagInput>> From<Vec<T>> for TagSelection {
    fn from(tags: Vec<T>) -> Self {
        Self::of(tags)
    }
}

impl<T: Into<TagInput>, const N: usize> From<[T; N]> for TagSelection {
    fn from(tags: [T; N]) -> Self {
        Self::of(tags)
    }
}

impl From<&str> for TagSelection {
    fn from(tag: &str) -> Self {
        Self::of([tag])
    }
}

impl From<String> for TagSelection {
    fn from(tag: String) -> Self {
        Self::of([tag])
    }
}

impl From<&Tag> for TagSelection {
    fn from(tag: &Tag) -> Self {
        Self::of([tag])
    }
}

impl From<Tag> for TagSelection {
    fn from(tag: Tag) -> Self {
        Self::of([tag])
    }
}

impl From<TagKey> for TagSelection {
    fn from(key: TagKey) -> Self {
        Self::of([key])
    }
}

impl From<&[Tag]> for TagSelection {
    fn from(tags: &[Tag]) -> Self {
        Self::of(tags.iter())
    }
}

impl From<&Vec<Tag>> for TagSelection {
    fn from(tags: &Vec<Tag>) -> Self {
        Self::of(tags.iter())
    }
}

impl From<TagInput> for TagSelection {
    fn from(tag: TagInput) -> Self {
        Self { tags: vec![tag] }
    }
}

/// A new tag (the PHP `TagData`). Build one with [`TagData::new`] and the setters.
#[derive(Debug, Clone, PartialEq)]
pub struct TagData {
    /// The name: a string in the current locale, or a locale map.
    pub name: Localized,
    /// The description.
    pub description: Option<Localized>,
    /// Manual slugs (curated types only).
    pub slug: Option<Localized>,
    /// `#rrggbb`.
    pub color: Option<String>,
    /// An icon.
    pub icon: Option<String>,
    /// The parent: `None` when not given, `Some(None)` for an explicit root.
    pub parent: Option<Option<Tag>>,
    /// The position among siblings (`None`: last).
    pub position: Option<i64>,
}

impl TagData {
    /// A tag named `name`.
    pub fn new(name: impl Into<Localized>) -> Self {
        Self {
            name: name.into(),
            description: None,
            slug: None,
            color: None,
            icon: None,
            parent: None,
            position: None,
        }
    }

    /// With a description.
    #[must_use]
    pub fn description(mut self, description: impl Into<Localized>) -> Self {
        self.description = Some(description.into());
        self
    }

    /// With manual slugs.
    #[must_use]
    pub fn slug(mut self, slug: impl Into<Localized>) -> Self {
        self.slug = Some(slug.into());
        self
    }

    /// With a colour.
    #[must_use]
    pub fn color(mut self, color: impl Into<String>) -> Self {
        self.color = Some(color.into());
        self
    }

    /// With an icon.
    #[must_use]
    pub fn icon(mut self, icon: impl Into<String>) -> Self {
        self.icon = Some(icon.into());
        self
    }

    /// Under `parent` (`None`: a root).
    #[must_use]
    pub fn under(mut self, parent: Option<Tag>) -> Self {
        self.parent = Some(parent);
        self
    }

    /// At `position` among its siblings.
    #[must_use]
    pub const fn position(mut self, position: i64) -> Self {
        self.position = Some(position);
        self
    }
}

/// Changes to a tag (the PHP `UpdateTagData`): every field left `None` stays as it is.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct UpdateTagData {
    /// New names, merged over the current ones.
    pub name: Option<Localized>,
    /// Description changes: `Some(None)` clears every locale; a map merges, its `None` values
    /// clearing their locales.
    pub description: Option<Option<Localized>>,
    /// Manual slugs, merged over the current ones (curated types only).
    pub slug: Option<Localized>,
    /// A new colour (`Some(None)` clears it).
    pub color: Option<Option<String>>,
    /// A new icon (`Some(None)` clears it).
    pub icon: Option<Option<String>>,
}

impl UpdateTagData {
    /// No changes yet.
    pub fn new() -> Self {
        Self::default()
    }

    /// Renames.
    #[must_use]
    pub fn name(mut self, name: impl Into<Localized>) -> Self {
        self.name = Some(name.into());
        self
    }

    /// Changes the description (`None` clears it).
    #[must_use]
    pub fn description(mut self, description: Option<Localized>) -> Self {
        self.description = Some(description);
        self
    }

    /// Sets manual slugs.
    #[must_use]
    pub fn slug(mut self, slug: impl Into<Localized>) -> Self {
        self.slug = Some(slug.into());
        self
    }

    /// Changes the colour (`None` clears it).
    #[must_use]
    pub fn color(mut self, color: Option<String>) -> Self {
        self.color = Some(color);
        self
    }

    /// Changes the icon (`None` clears it).
    #[must_use]
    pub fn icon(mut self, icon: Option<String>) -> Self {
        self.icon = Some(icon);
        self
    }
}

/// What a tagging write changed (the PHP `TagChanges`).
#[derive(Debug, Clone, PartialEq)]
pub struct TagChanges {
    /// The record.
    pub taggable: TaggableRef,
    /// The tags newly attached.
    pub attached: Vec<Tag>,
    /// The tags detached.
    pub detached: Vec<Tag>,
    /// The attached tags this write created.
    pub created: Vec<Tag>,
    /// The attached tags this write restored from the trash.
    pub restored: Vec<Tag>,
}

impl TagChanges {
    pub(crate) fn none(taggable: TaggableRef) -> Self {
        Self {
            taggable,
            attached: Vec::new(),
            detached: Vec::new(),
            created: Vec::new(),
            restored: Vec::new(),
        }
    }

    /// Whether nothing was attached or detached.
    pub fn is_empty(&self) -> bool {
        self.attached.is_empty() && self.detached.is_empty()
    }

    /// Only the changes to tags of the type `name`.
    #[must_use]
    pub fn of_type(&self, name: &str) -> Self {
        let filter = |tags: &[Tag]| tags.iter().filter(|tag| tag.tag_type == name).cloned().collect();
        Self {
            taggable: self.taggable.clone(),
            attached: filter(&self.attached),
            detached: filter(&self.detached),
            created: filter(&self.created),
            restored: filter(&self.restored),
        }
    }
}

/// The result of a merge (the PHP `TagMerge`).
#[derive(Debug, Clone, PartialEq)]
pub struct TagMerge {
    /// The surviving tag, with its new usage count.
    pub into: Tag,
    /// Taggings moved onto it.
    pub moved: u64,
    /// Taggings dropped because the record already carried it.
    pub deduplicated: u64,
    /// The merged tag, now deleted.
    pub from: Tag,
}

/// One tag in a tree, with its children (the PHP `TagNode`).
#[derive(Debug, Clone, PartialEq)]
pub struct TagNode {
    /// The tag.
    pub tag: Tag,
    /// Its children, ordered by position then key.
    pub children: Vec<TagNode>,
}

/// What `repair` fixes (the PHP `RepairOptions`): everything by default.
// One flag per PHP twin option.
#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RepairOptions {
    /// Recompute paths and depths.
    pub paths: bool,
    /// Recompute scope keys.
    pub scope_keys: bool,
    /// Recount usage counts.
    pub counts: bool,
    /// Delete taggings whose record or tag is gone.
    pub orphans: bool,
    /// Only tags of this type.
    pub tag_type: Option<String>,
    /// Report without writing.
    pub dry_run: bool,
}

impl Default for RepairOptions {
    fn default() -> Self {
        Self {
            paths: true,
            scope_keys: true,
            counts: true,
            orphans: true,
            tag_type: None,
            dry_run: false,
        }
    }
}

/// What `repair` fixed, or would fix in a dry run (the PHP `RepairReport`).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize)]
pub struct RepairReport {
    /// Paths and depths rewritten.
    pub paths: u64,
    /// Tags in a parent cycle, left alone.
    pub cycles: u64,
    /// Scope keys rewritten.
    pub scope_keys: u64,
    /// Usage counts corrected.
    pub counts: u64,
    /// Taggings of records that no longer exist, removed.
    pub orphans: u64,
    /// Taggable types that name no registered model, left alone.
    pub unresolvable_types: Vec<String>,
    /// Whether nothing was written.
    pub dry_run: bool,
    /// Taggings of deleted tags, removed.
    pub trashed_taggings: u64,
}

impl RepairReport {
    /// Whether nothing needed fixing.
    pub fn is_clean(&self) -> bool {
        self.paths == 0
            && self.cycles == 0
            && self.scope_keys == 0
            && self.counts == 0
            && self.orphans == 0
            && self.unresolvable_types.is_empty()
            && self.trashed_taggings == 0
    }
}

/// One problem the doctor found (the PHP `DoctorFinding`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DoctorFinding {
    /// How serious it is.
    pub severity: FindingSeverity,
    /// The area: `types`, `limits`, `trees`, `indexes`, `locales`, `keys`, `scopes`, …
    pub section: String,
    /// What is wrong, and how to fix it.
    pub message: String,
}

/// A stored tag and how it got there (the PHP `StoredTag`).
#[derive(Debug, Clone)]
pub(crate) struct StoredTag {
    pub tag: Tag,
    pub created: bool,
    pub restored: bool,
}

impl StoredTag {
    pub(crate) const fn found(tag: Tag) -> Self {
        Self {
            tag,
            created: false,
            restored: false,
        }
    }
}
