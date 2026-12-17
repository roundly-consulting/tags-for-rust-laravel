//! Tag keys (the PHP twin's `KeyShape` and `TagKey`): the tags table's own key type, chosen at
//! build time, and the shapes a key may arrive in.

use std::fmt;

use package_toolkit_for_rust_laravel::reference::RefKey;
use serde::{Deserialize, Serialize};

#[cfg(all(feature = "ulid-ids", feature = "uuid-ids"))]
compile_error!("enable one of the `ulid-ids` and `uuid-ids` features, not both");

/// The tags table's own key: an auto-incrementing integer, or a ULID / version 7 UUID with the
/// `ulid-ids` / `uuid-ids` feature (`TAGS_PRIMARY_KEY_TYPE`).
#[cfg(not(any(feature = "ulid-ids", feature = "uuid-ids")))]
pub type TagId = i64;
/// The tags table's own key (the `ulid-ids` feature): `laravel::str::Ulid`, bound, stored and
/// printed lower case as PHP's `HasUlids` writes it.
#[cfg(feature = "ulid-ids")]
pub type TagId = laravel::str::Ulid;
/// The tags table's own key (the `uuid-ids` feature).
#[cfg(feature = "uuid-ids")]
pub type TagId = laravel::str::Uuid;

/// The key type this build stores (`bigint`, `ulid` or `uuid`).
pub const fn primary_key_type() -> &'static str {
    if cfg!(feature = "ulid-ids") {
        "ulid"
    } else if cfg!(feature = "uuid-ids") {
        "uuid"
    } else {
        "bigint"
    }
}

#[cfg(all(feature = "ulid-keys", feature = "uuid-keys"))]
compile_error!("enable one of the `ulid-keys` and `uuid-keys` features, not both");

/// The key of a tagged record or a scope owner, as the `taggable_id` and `scope_id` columns store
/// it: an integer, or a ULID / UUID with the `ulid-keys` / `uuid-keys` feature (`TAGS_KEY_TYPE`).
#[cfg(not(any(feature = "ulid-keys", feature = "uuid-keys")))]
pub type HostKey = i64;
/// The key of a tagged record or a scope owner (the `ulid-keys` feature): `laravel::str::Ulid`,
/// bound and stored lower case as PHP's `HasUlids` writes it.
#[cfg(feature = "ulid-keys")]
pub type HostKey = laravel::str::Ulid;
/// The key of a tagged record or a scope owner (the `uuid-keys` feature).
#[cfg(feature = "uuid-keys")]
pub type HostKey = laravel::str::Uuid;

/// The host key type this build stores (`bigint`, `ulid` or `uuid`): what `TAGS_KEY_TYPE` must
/// say.
pub const fn host_key_type() -> &'static str {
    if cfg!(feature = "ulid-keys") {
        "ulid"
    } else if cfg!(feature = "uuid-keys") {
        "uuid"
    } else {
        "bigint"
    }
}

/// `key` as a host key, only in a canonical spelling, so one row never answers to many keys: an
/// integer as `5` or `"5"` (never `"05"`, `"+5"`, `" 5"`); a UUID in its lowercase hyphenated
/// form; a ULID in its 26 characters, all lower case (as PHP's `HasUlids` stores it)
/// or all upper case.
pub fn parse_host_key(key: &RefKey) -> Option<HostKey> {
    #[cfg(not(any(feature = "ulid-keys", feature = "uuid-keys")))]
    {
        key.as_int()
    }
    #[cfg(feature = "uuid-keys")]
    {
        match key {
            RefKey::String(id) => id.parse::<HostKey>().ok().filter(|uuid| uuid.to_string() == *id),
            RefKey::Int(_) => None,
        }
    }
    // All upper or all lower case; `Ulid`'s own parser would also take mixed case.
    #[cfg(feature = "ulid-keys")]
    {
        match key {
            RefKey::String(id) => package_toolkit_for_rust_laravel::ulid::parse_one_case(id),
            RefKey::Int(_) => None,
        }
    }
}

/// A host key named in request text (the `scope` query's `alias:key`), canonical spellings only:
/// an integer as `5` (never `05`), or a UUID / ULID as [`parse_host_key`] takes it.
pub fn parse_host_text(key: &str) -> Option<HostKey> {
    #[cfg(not(any(feature = "ulid-keys", feature = "uuid-keys")))]
    {
        package_toolkit_for_rust_laravel::reference::parse_int_key(key)
    }
    #[cfg(any(feature = "ulid-keys", feature = "uuid-keys"))]
    {
        parse_host_key(&RefKey::String(key.to_owned()))
    }
}

/// A host key as PHP spells it in derived text (scope keys): the integer, or the UUID / ULID in
/// lower case (PHP's models mint lower-case ULIDs), so both runtimes write the same scope key.
pub fn host_text(id: HostKey) -> String {
    id.to_string()
}

/// Whether `key` is an unsigned decimal of at most 19 digits that fits a signed 64-bit integer
/// (the PHP `KeyShape::isBigInt`): `"05"` fits, `"-1"`, `"1.0"` and `"9223372036854775808"` don't.
pub fn is_bigint(key: &str) -> bool {
    if key.is_empty() || key.len() > 19 || !key.bytes().all(|byte| byte.is_ascii_digit()) {
        return false;
    }
    key.len() < 19 || key <= "9223372036854775807"
}

fn is_uuid(key: &str) -> bool {
    let bytes = key.as_bytes();
    bytes.len() == 36
        && bytes.iter().enumerate().all(|(index, byte)| match index {
            8 | 13 | 18 | 23 => *byte == b'-',
            _ => byte.is_ascii_hexdigit(),
        })
}

fn is_ulid(key: &str) -> bool {
    let bytes = key.as_bytes();
    bytes.len() == 26
        && bytes[0] <= b'7'
        && bytes.iter().all(|byte| {
            let upper = byte.to_ascii_uppercase();
            upper.is_ascii_digit() || (upper.is_ascii_uppercase() && !matches!(upper, b'I' | b'L' | b'O' | b'U'))
        })
}

/// Whether `key` has the shape of `kind` (`bigint`, `uuid`, `ulid`).
pub fn fits(key: &str, kind: &str) -> bool {
    match kind {
        "uuid" => is_uuid(key),
        "ulid" => is_ulid(key),
        _ => is_bigint(key),
    }
}

/// Whether `key` has the shape of this build's tag keys (the PHP `KeyShape::isTagKey`).
pub fn is_tag_key(key: &str) -> bool {
    fits(key, primary_key_type())
}

/// `key` as a tag key, when it has the shape: leading zeros dropped, a UUID and a ULID lowercased
/// (PHP's `KeyShape::canonical` upper-cases a ULID for its in-memory maps only; the rows hold lower
/// case). A ULID reads in any case, as PHP's `Str::isUlid` takes it.
pub fn parse(key: &str) -> Option<TagId> {
    if !is_tag_key(key) {
        return None;
    }
    #[cfg(feature = "ulid-ids")]
    {
        key.parse::<TagId>().ok()
    }
    #[cfg(not(feature = "ulid-ids"))]
    {
        key.parse().ok()
    }
}

/// The canonical text of a key (the PHP `KeyShape::canonical`): the form paths and lookups use.
pub fn canonical(key: &str) -> String {
    match parse(key) {
        Some(id) => id.to_string(),
        None => key.to_owned(),
    }
}

/// The text of a stored key.
// By reference: the key is a `String` under neither the `ulid` nor `uuid` feature only by chance.
#[allow(clippy::trivially_copy_pass_by_ref)]
pub fn text(id: &TagId) -> String {
    id.to_string()
}

/// A tag key given explicitly (the PHP `TagKey`): a string that may only ever mean a key, never a
/// name, even when it is all digits.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct TagKey(pub String);

impl TagKey {
    /// A key.
    // By value, so `TagKey::of(5)` reads naturally.
    #[allow(clippy::needless_pass_by_value)]
    pub fn of(key: impl ToString) -> Self {
        Self(key.to_string())
    }

    /// Keys from a list (the PHP `TagKey::many`).
    pub fn many<K: ToString>(keys: impl IntoIterator<Item = K>) -> Vec<Self> {
        keys.into_iter().map(Self::of).collect()
    }

    /// Whether the key has this build's key shape.
    pub fn is_well_formed(&self) -> bool {
        is_tag_key(&self.0)
    }

    /// The canonical text, the form paths and lookups use (`"05"` reads as `"5"`).
    pub fn canonical(&self) -> String {
        canonical(&self.0)
    }
}

impl fmt::Display for TagKey {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

/// Fails when a page holds a tag key at or before the walk's cursor `after`: the next page would
/// repeat this one forever. A ULID binds lower case (`laravel::str::Ulid`, as PHP's `HasUlids` stores it); a
/// table that still mixes cases (rows an upper-case writer left) breaks byte-order paging, so the
/// walk keeps this guard.
pub(crate) fn advanced(after: Option<TagId>, page: &[crate::Tag]) -> laravel::Result<()> {
    match after {
        Some(after) if page.iter().any(|tag| tag.id <= after) => Err(laravel::Error::msg(format!(
            "Paging [tags] stopped: the keys did not move past [{after}]. ULID keys must be stored lower case."
        ))),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bigint_shapes_match_php() {
        assert!(is_bigint("05"));
        assert!(is_bigint("9223372036854775807"));
        assert!(!is_bigint("9223372036854775808"));
        assert!(!is_bigint("-1"));
        assert!(!is_bigint(""));
        assert!(!is_bigint("1.0"));
        assert!(!is_bigint("12345678901234567890"));
    }

    #[test]
    fn uuid_and_ulid_shapes() {
        assert!(fits("0190a4b2-7c3e-7d4f-8a9b-0c1d2e3f4a5b", "uuid"));
        assert!(!fits("0190a4b27c3e7d4f8a9b0c1d2e3f4a5b", "uuid"));
        assert!(fits("01ARZ3NDEKTSV4RRFFQ69G5FAV", "ulid"));
        assert!(fits("01arz3ndektsv4rrffq69g5fav", "ulid"));
        assert!(!fits("81ARZ3NDEKTSV4RRFFQ69G5FAV", "ulid"));
        assert!(!fits("01ARZ3NDEKTSV4RRFFQ69G5FAU", "ulid"));
    }

    #[cfg(not(any(feature = "ulid-ids", feature = "uuid-ids")))]
    #[test]
    fn canonical_drops_leading_zeros() {
        assert_eq!(canonical("0005"), "5");
        assert_eq!(canonical("0"), "0");
        assert_eq!(canonical("abc"), "abc");
        assert_eq!(parse("07"), Some(7));
        assert_eq!(TagKey::of(7).to_string(), "7");
        assert!(TagKey::of("x").canonical() == "x" && !TagKey::of("x").is_well_formed());
        assert_eq!(TagKey::many([1, 2]).len(), 2);
        assert_eq!(text(&3), "3");
    }

    /// A host ULID reads all upper or all lower case; a mixed-case spelling names no row.
    #[cfg(feature = "ulid-keys")]
    #[test]
    fn host_ulids_refuse_mixed_case() {
        let lower = "01arz3ndektsv4rrffq69g5fav";
        let key = |text: &str| parse_host_key(&RefKey::String(text.to_owned()));
        assert_eq!(key(lower).map(|id| id.to_string()).as_deref(), Some(lower));
        assert_eq!(key(&lower.to_uppercase()), key(lower));
        assert_eq!(key("01Arz3NDEKTSV4RRFFQ69G5FAV"), None);
        assert_eq!(parse_host_text("01arz3ndektsv4rrffq69G5FAV"), None);
    }
}
