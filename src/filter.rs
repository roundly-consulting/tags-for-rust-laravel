//! The query-builder filter over a host model's tags (the PHP `TagsFilter`):
//! `?filter[genre]=jazz,rock` matches records carrying any (`any`), every (`all`) or none
//! (`none`) of the tags.
//!
//! The query-builder twin's filters are synchronous, and finding tags by name reads the database,
//! so the filter resolves the request's value first and hands the builder a ready condition:
//!
//! ```ignore
//! let genres = TagsFilter::any("genre").with_descendants().resolve::<Article>("genre", &request).await?;
//! let articles = QueryBuilder::new(Article::query(), &request)
//!     .allowed_filters([genres])
//!     .build()?
//!     .get()
//!     .await?;
//! ```

use laravel::db::{self, Condition};
use laravel::http::Request;
use laravel::model::Model;
use package_toolkit_for_rust_laravel::reference::ModelRef;
use query_builder_for_rust_laravel::{AllowedFilter, FilterInput, QueryBuilderRequest};

use crate::data::{TagInput, TagSelection};
use crate::error::TagsError;
use crate::scopes::{self, HostColumns, TagFilter};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    Any,
    All,
    None,
}

/// A tag filter of one type.
#[derive(Debug, Clone)]
pub struct TagsFilter {
    mode: Mode,
    tag_type: String,
    descendants: bool,
    within: Option<ModelRef>,
    by_id: bool,
}

impl TagsFilter {
    fn new(mode: Mode, tag_type: impl Into<String>) -> Self {
        Self {
            mode,
            tag_type: tag_type.into(),
            descendants: false,
            within: None,
            by_id: false,
        }
    }

    /// Records carrying any of the tags.
    pub fn any(tag_type: impl Into<String>) -> Self {
        Self::new(Mode::Any, tag_type)
    }

    /// Records carrying every one of the tags.
    pub fn all(tag_type: impl Into<String>) -> Self {
        Self::new(Mode::All, tag_type)
    }

    /// Records carrying none of the tags.
    pub fn none(tag_type: impl Into<String>) -> Self {
        Self::new(Mode::None, tag_type)
    }

    /// A hierarchical tag also matches its descendants.
    #[must_use]
    pub const fn with_descendants(mut self) -> Self {
        self.descendants = true;
        self
    }

    /// Names are looked up in `scope` and globally.
    #[must_use]
    pub fn within(mut self, scope: Option<ModelRef>) -> Self {
        self.within = scope;
        self
    }

    /// Values are keys, never names.
    #[must_use]
    pub const fn by_id(mut self) -> Self {
        self.by_id = true;
        self
    }

    /// The condition `value` asks for on the model `M`, `None` when it holds no usable value.
    ///
    /// # Errors
    ///
    /// An unknown type, or a database failure.
    pub async fn condition<M: Model>(&self, value: &FilterInput) -> Result<Option<Condition>, TagsError> {
        let values: Vec<TagInput> = value
            .texts()
            .into_iter()
            .filter(|item| !item.trim().is_empty())
            .map(TagInput::Name)
            .collect();
        if values.is_empty() {
            return Ok(None);
        }
        let filter = TagFilter {
            tags: TagSelection { tags: values },
            tag_type: Some(self.tag_type.clone()),
            descendants: self.descendants,
            within: self.within.clone(),
            by_id: self.by_id,
        };
        let host = HostColumns::of::<M>();
        Ok(Some(match self.mode {
            Mode::Any => scopes::any(&host, &filter).await?,
            Mode::All => scopes::all(&host, &filter).await?,
            Mode::None => scopes::none(&host, &filter).await?,
        }))
    }

    /// The allowed filter `name`, with the request's `filter[name]` resolved.
    ///
    /// # Errors
    ///
    /// As [`condition`](Self::condition).
    pub async fn resolve<M: Model + 'static>(
        &self,
        name: &str,
        request: &Request,
    ) -> Result<AllowedFilter<M>, TagsError> {
        let condition = match QueryBuilderRequest::from_request(request).filter(name) {
            Some(value) => self.condition::<M>(&value).await?,
            None => None,
        };
        let condition = condition.unwrap_or_else(|| db::all(Vec::<Condition>::new()));
        Ok(AllowedFilter::scope(name.to_owned(), move |_: &FilterInput| {
            condition.clone()
        }))
    }
}
