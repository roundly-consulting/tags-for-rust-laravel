//! Scope keys (the PHP twin's `ScopeKey`): `{morph}#{id}` for a scoped tag, `''` for a global
//! one, so the unique slug indexes bind global tags too (NULLs never collide).

use package_toolkit_for_rust_laravel::reference::{ModelRef, RefKey};

use crate::error::TagsError;

/// The scope key of global tags.
pub const GLOBAL: &str = "";

/// The longest scope key.
pub const MAX_LENGTH: usize = 300;

/// `key` as an integer: an integer key, or a string spelling one canonically (`"5"`; `"05"`,
/// `"+5"` and `" 5"` are not integers).
pub fn integer_key(key: &RefKey) -> Option<i64> {
    key.as_int()
}

/// The scope owner's columns: its morph name and integer key.
///
/// # Errors
///
/// [`TagsError::KeyTypeMismatch`] when the key isn't an integer (`TAGS_KEY_TYPE=bigint`).
pub fn columns(scope: &ModelRef) -> Result<(String, i64), TagsError> {
    let id = integer_key(&scope.id).ok_or_else(|| TagsError::key_type_mismatch(&scope.kind))?;
    Ok((scope.kind.clone(), id))
}

/// The scope key of `scope` (`''` for none).
///
/// # Errors
///
/// [`TagsError::KeyTypeMismatch`] for a non-integer key, and [`TagsError::InvalidArgument`] for a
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
pub fn from_columns(kind: Option<&str>, id: Option<i64>) -> Result<String, TagsError> {
    let (Some(kind), Some(id)) = (kind.filter(|kind| !kind.is_empty()), id) else {
        return Ok(GLOBAL.to_owned());
    };
    let key = format!("{kind}#{id}");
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
}
