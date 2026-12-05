//! Materialised paths (the PHP twin's `TagPath`): a tag's `path` lists its ancestors' keys,
//! root first, between slashes, so a subtree is one `LIKE 'prefix%'` away.

use crate::models::Tag;

/// The path of a root tag.
pub const ROOT: &str = "/";

/// The path of a child of `parent` (`/` for a root).
pub fn under(parent: Option<&Tag>) -> String {
    parent.map_or_else(|| ROOT.to_owned(), subtree_prefix)
}

/// The depth of a child of `parent` (1 for a root).
pub fn depth_under(parent: Option<&Tag>) -> i64 {
    parent.map_or(1, |parent| parent.depth + 1)
}

/// The path every descendant of `tag` starts with.
pub fn subtree_prefix(tag: &Tag) -> String {
    format!("{}{}/", tag.path, tag.key_text())
}

/// Whether `candidate` is `tag` or one of its descendants.
pub fn is_within(candidate: &Tag, tag: &Tag) -> bool {
    format!("{}{}/", candidate.path, candidate.key_text()).contains(&format!("/{}/", tag.key_text()))
}

/// The keys a path lists, root first.
pub fn ancestor_keys(path: &str) -> Vec<String> {
    path.split('/')
        .filter(|segment| !segment.is_empty())
        .map(str::to_owned)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_split_into_keys() {
        assert_eq!(ancestor_keys("/"), Vec::<String>::new());
        assert_eq!(ancestor_keys("/1/4/"), vec!["1".to_owned(), "4".to_owned()]);
    }
}
