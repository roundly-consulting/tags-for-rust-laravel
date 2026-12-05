//! Who may read and manage tags over the JSON API (the PHP `Access` with its Gate abilities).

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

use laravel::http::Request;
use package_toolkit_for_rust_laravel::async_trait;
use package_toolkit_for_rust_laravel::reference::ModelRef;

use crate::config::TagsConfig;
use crate::support::scope_key;
use crate::types::TagType;

/// The application's answers to the PHP twin's Gate abilities (`tags.manage`, `tags.scope` and
/// the optional view ability). Laravel Rust has no named Gate, so bind one implementation:
///
/// ```ignore
/// app.instance_as(Arc::new(AdminsManageTags) as Arc<dyn TagsGate>);
/// ```
///
/// Without one, every ability is denied, as an undefined Gate ability is: the API can read (the
/// view ability is blank by default) but not write, and no request may pick a scope.
#[async_trait]
pub trait TagsGate: Send + Sync {
    /// Whether the request's user may perform `ability` (`TAGS_ABILITY_MANAGE` or
    /// `TAGS_ABILITY_VIEW`) on the type in `scope` (`None`: the global tags). `scope` carries the
    /// scope model's morph name and key.
    async fn allows(&self, ability: &str, request: &Request, tag_type: &TagType, scope: Option<&ModelRef>) -> bool;

    /// Whether the request's user may use `scope` (`TAGS_ABILITY_SCOPE`).
    async fn allows_scope(&self, ability: &str, request: &Request, scope: &ModelRef) -> bool;
}

/// One request's authorization, memoised per type and scope as the PHP twin memoises it on the
/// request.
pub(crate) struct Access<'r> {
    request: &'r Request,
    gate: Option<Arc<dyn TagsGate>>,
    config: TagsConfig,
    memo: Mutex<HashMap<String, bool>>,
}

impl<'r> Access<'r> {
    pub(crate) async fn of(request: &'r Request, config: TagsConfig) -> Self {
        let gate = laravel::resolve::<dyn TagsGate>().await.ok().map(Arc::from);
        Self {
            request,
            gate,
            config,
            memo: Mutex::new(HashMap::new()),
        }
    }

    fn remembered(&self, key: &str) -> Option<bool> {
        self.memo
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(key)
            .copied()
    }

    fn remember(&self, key: String, answer: bool) -> bool {
        self.memo
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(key, answer);
        answer
    }

    async fn ask(&self, memo: &str, ability: &str, tag_type: &TagType, scope: Option<&ModelRef>) -> bool {
        let key = format!("{memo}:{}:{}", tag_type.name, scope_key::of(scope).unwrap_or_default());
        if let Some(known) = self.remembered(&key) {
            return known;
        }
        let answer = match &self.gate {
            Some(gate) => gate.allows(ability, self.request, tag_type, scope).await,
            None => false,
        };
        self.remember(key, answer)
    }

    /// Whether the user manages the type in `scope`.
    pub(crate) async fn can_manage(&self, tag_type: &TagType, scope: Option<&ModelRef>) -> bool {
        let ability = self.config.ability_manage.clone();
        self.ask("manage", &ability, tag_type, scope).await
    }

    /// Whether the user may read the type in `scope` (always, without a view ability).
    pub(crate) async fn can_view(&self, tag_type: &TagType, scope: Option<&ModelRef>) -> bool {
        match self.config.view_ability() {
            None => true,
            Some(ability) => {
                let ability = ability.to_owned();
                self.ask("view", &ability, tag_type, scope).await
            }
        }
    }

    /// Whether the user may use `scope`.
    pub(crate) async fn can_use_scope(&self, scope: &ModelRef) -> bool {
        match &self.gate {
            Some(gate) => gate.allows_scope(&self.config.ability_scope, self.request, scope).await,
            None => false,
        }
    }

    /// Whether the user sees the type at all: a private type only for its managers.
    pub(crate) async fn can_see(&self, tag_type: &TagType, scope: Option<&ModelRef>) -> bool {
        !tag_type.private || self.can_manage(tag_type, scope).await
    }
}
