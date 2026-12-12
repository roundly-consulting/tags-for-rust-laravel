//! Scope keys (the PHP twin's `ScopeKey`): `{morph}#{id}` for a scoped tag, `''` for a global
//! one, so the unique slug indexes bind global tags too (NULLs never collide).

use package_toolkit_for_rust_laravel::reference::{ModelRef, RefKey};

use crate::error::TagsError;
use crate::keys::{self, HostKey};

/// The scope key of global tags.
pub const GLOBAL: &str = "";

/// The longest scope key.
pub const MAX_LENGTH: usize = 300;

/// `key` as a host key of this build ([`HostKey`]), canonical spellings only (`"5"`; `"05"`,
/// `"+5"` and `" 5"` name no row).
pub fn host_key(key: &RefKey) -> Option<HostKey> {
    keys::parse_host_key(key)
}

/// The scope owner's columns: its morph name and key.
///
/// # Errors
///
/// [`TagsError::KeyTypeMismatch`] when the key isn't one `TAGS_KEY_TYPE` stores.
pub fn columns(scope: &ModelRef) -> Result<(String, HostKey), TagsError> {
    let id = host_key(&scope.id).ok_or_else(|| TagsError::key_type_mismatch(&scope.kind))?;
    Ok((scope.kind.clone(), id))
}

/// The scope key of `scope` (`''` for none).
///
/// # Errors
///
/// [`TagsError::KeyTypeMismatch`] for a key the build doesn't store, and [`TagsError::InvalidArgument`] for a
/// reference longer than [`MAX_LENGTH`].
pub fn of(scope: Option<&ModelRef>) -> Result<String, TagsError> {
    match scope {
        None => Ok(GLOBAL.to_owned()),
        Some(scope) => {
            let (kind, id) = columns(scope)?;
            from_columns(Some(&kind), Some(id))
        }
    }
}

/// The scope key stored columns make.
///
/// # Errors
///
/// [`TagsError::InvalidArgument`] for a reference longer than [`MAX_LENGTH`].
pub fn from_columns(kind: Option<&str>, id: Option<HostKey>) -> Result<String, TagsError> {
    let (Some(kind), Some(id)) = (kind.filter(|kind| !kind.is_empty()), id) else {
        return Ok(GLOBAL.to_owned());
    };
    let key = format!("{kind}#{}", keys::host_text(id));
    if key.chars().count() > MAX_LENGTH {
        return Err(TagsError::InvalidArgument(format!(
            "A tag scope reference is longer than {MAX_LENGTH} characters: register a shorter morph alias for the scope model."
        )));
    }
    Ok(key)
}

/// The scope keys a read sees: the scope's and the global one, or only global without a scope.
///
/// # Errors
///
/// As [`of`].
pub fn readable(scope: Option<&ModelRef>, include_global: bool) -> Result<Vec<String>, TagsError> {
    match scope {
        None => Ok(vec![GLOBAL.to_owned()]),
        Some(scope) if include_global => Ok(vec![of(Some(scope))?, GLOBAL.to_owned()]),
        Some(scope) => Ok(vec![of(Some(scope))?]),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(not(any(feature = "ulid-keys", feature = "uuid-keys")))]
    #[test]
    fn scope_keys_match_php() {
        assert_eq!(of(None).unwrap(), "");
        assert_eq!(of(Some(&ModelRef::new("team", 5))).unwrap(), "team#5");
        assert_eq!(of(Some(&ModelRef::new("team", "5"))).unwrap(), "team#5");
        // Canonical keys only: one row never answers to many spellings.
        for spelling in ["05", "+5", " 5"] {
            assert!(of(Some(&ModelRef::new("team", spelling))).is_err(), "{spelling}");
        }
        assert!(of(Some(&ModelRef::new("team", "abc"))).is_err());
        assert_eq!(from_columns(Some(""), Some(1)).unwrap(), "");
        assert!(from_columns(Some(&"x".repeat(400)), Some(1)).is_err());
        assert_eq!(
            readable(Some(&ModelRef::new("team", 1)), false).unwrap(),
            vec!["team#1".to_owned()]
        );
    }

    #[cfg(any(feature = "ulid-keys", feature = "uuid-keys"))]
    #[test]
    fn string_scope_keys_match_php() {
        // PHP writes the key as the model holds it: UUIDs and `HasUlids` ULIDs in lower case.
        let (canonical, lower) = if cfg!(feature = "ulid-keys") {
            ("01HZY3M5Q8V2N4K6R9T0W1X2Y3", "01hzy3m5q8v2n4k6r9t0w1x2y3")
        } else {
            (
                "0193b6a2-6f1e-7c3a-9d2b-4c5e6f708192",
                "0193b6a2-6f1e-7c3a-9d2b-4c5e6f708192",
            )
        };
        let expected = format!("team#{lower}");
        assert_eq!(of(Some(&ModelRef::new("team", canonical))).unwrap(), expected);
        assert_eq!(of(Some(&ModelRef::new("team", lower))).unwrap(), expected);
        assert!(of(Some(&ModelRef::new("team", 5))).is_err());
        assert!(of(Some(&ModelRef::new("team", "5"))).is_err());
        assert!(of(Some(&ModelRef::new("team", format!(" {canonical}")))).is_err());
        assert_eq!(of(None).unwrap(), GLOBAL);
    }
}
