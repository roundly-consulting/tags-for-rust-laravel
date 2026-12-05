use std::sync::Arc;

use laravel::db::{self, col, values};
use package_toolkit_for_rust_laravel::reference::ModelRef;

use crate::data::TagInput;
use crate::error::TagsError;
use crate::events::TagsReordered;
use crate::keys;
use crate::models::Tag;
use crate::support::{scope_key, tree_lock, tx};
use crate::types::TagTypeRegistry;

/// Puts siblings in the order given; the ones left out follow in their current order (the PHP
/// `ReorderTagsAction`). Dispatches [`TagsReordered`] when a position changed.
#[derive(Debug, Clone)]
pub struct ReorderTags {
    registry: Arc<TagTypeRegistry>,
}

impl ReorderTags {
    /// The action over `registry`.
    pub const fn new(registry: Arc<TagTypeRegistry>) -> Self {
        Self { registry }
    }

    /// Orders the children of `parent` (`None`: the roots) of `tag_type` in `scope`.
    ///
    /// # Errors
    ///
    /// [`TagsError::NotFound`] when the parent or a listed tag isn't one of those siblings.
    pub async fn execute(
        &self,
        tag_type: &str,
        scope: Option<&ModelRef>,
        parent: Option<&Tag>,
        order: Vec<TagInput>,
    ) -> Result<Vec<Tag>, TagsError> {
        let tag_type = self.registry.resolve(tag_type)?;
        let scope_key = scope_key::of(scope)?;
        let parent = parent.cloned();
        tx::run(move |nested| {
            let (tag_type, scope_key, parent, order) =
                (tag_type.clone(), scope_key.clone(), parent.clone(), order.clone());
            async move {
                tree_lock::lock(&tag_type.name, &scope_key).await?;
                let siblings_of = |parent: Option<&Tag>| {
                    Tag::query()
                        .filter(Tag::live())
                        .filter(Tag::tag_type.eq(tag_type.name.clone()))
                        .filter(Tag::scope_key.eq(scope_key.clone()))
                        .filter(match parent {
                            Some(parent) => Tag::parent_id.eq(Some(parent.id)),
                            None => Tag::parent_id.is_null(),
                        })
                };
                let mut keys = siblings_of(parent.as_ref()).pluck(Tag::id).await?;
                keys.extend(parent.as_ref().map(|parent| parent.id));
                tree_lock::lock_tags(keys).await?;
                let parent = match parent {
                    None => None,
                    Some(parent) => {
                        let query = Tag::query()
                            .filter(Tag::live())
                            .filter(Tag::id.eq(parent.id))
                            .filter(Tag::tag_type.eq(tag_type.name.clone()))
                            .filter(Tag::scope_key.eq(scope_key.clone()));
                        let query = if nested { query.lock_for_update() } else { query };
                        Some(query.first().await?.ok_or_else(TagsError::not_found)?)
                    }
                };
                let query = siblings_of(parent.as_ref()).order_by(Tag::position).order_by(Tag::id);
                let query = if nested { query.lock_for_update() } else { query };
                let siblings = query.get().await?;
                let mut listed: Vec<Tag> = Vec::new();
                for item in order {
                    let key = match item {
                        TagInput::Tag(tag) => tag.key_text(),
                        TagInput::Key(key) => keys::canonical(&key.0),
                        TagInput::Name(text) => keys::canonical(&text),
                    };
                    let found = siblings
                        .iter()
                        .find(|tag| tag.key_text() == key)
                        .ok_or_else(TagsError::not_found)?;
                    match listed.iter_mut().find(|seen| seen.id == found.id) {
                        Some(seen) => *seen = found.clone(),
                        None => listed.push(found.clone()),
                    }
                }
                let mut ordered = listed.clone();
                ordered.extend(
                    siblings
                        .iter()
                        .filter(|tag| !listed.iter().any(|seen| seen.id == tag.id))
                        .cloned(),
                );
                let mut changed = false;
                for (position, tag) in (0_i64..).zip(ordered.iter_mut()) {
                    if tag.position != position {
                        db::table("tags")
                            .filter(col("id").eq(tag.id))
                            .update(values! { position: position })
                            .await?;
                        tag.position = position;
                        changed = true;
                    }
                }
                if changed {
                    TagsReordered {
                        tag_type: tag_type.name.clone(),
                        parent: parent.clone(),
                        tags: ordered.clone(),
                    }
                    .dispatch()
                    .await?;
                }
                Ok(ordered)
            }
        })
        .await
    }
}
