//! The service provider: config, translations, the type registry, the host models, the API,
//! migrations, commands and the JSON API routes.

use std::fmt;
use std::sync::Arc;

use laravel::config::{Config, Env};
use laravel::container::{Container, Registrar};
use laravel::embed::Embedded;
use laravel::event::Event;
use laravel::foundation::ServiceProvider;
use laravel::model::Deleted;
use package_toolkit_for_rust_laravel::reference::RefKey;
use package_toolkit_for_rust_laravel::{reference, translation};

use crate::NAMESPACE;
use crate::config::TagsConfig;
use crate::contract::TagsApi;
use crate::error::TagsError;
use crate::hosts::{HostModel, Taggable, TaggableRef};
use crate::manager::TagsManager;
use crate::types::TagTypeRegistry;

static LANG: Embedded = laravel::embed!("resources/lang");

laravel::db::migrations!(fn migrations = "database/migrations");

type Listen = Arc<dyn Fn(&mut Registrar) + Send + Sync>;
type Mount = Arc<dyn Fn(&mut Registrar, &TagsConfig) + Send + Sync>;

/// Registers the package. Name the host models that carry tags and the owners tags are scoped
/// to (the PHP `tags.taggables` and `tags.scopes` lists), each under the alias the JSON API
/// accepts:
///
/// ```ignore
/// providers.add(
///     TagsServiceProvider::new()
///         .taggable::<Article>("article")
///         .scope::<Team>("team"),
/// );
/// ```
#[derive(Clone, Default)]
pub struct TagsServiceProvider {
    scopes: Vec<HostModel>,
    taggables: Vec<HostModel>,
    listeners: Vec<Listen>,
    mount: Option<Mount>,
    without_routes: bool,
}

impl fmt::Debug for TagsServiceProvider {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("TagsServiceProvider")
            .field("scopes", &self.scopes)
            .field("taggables", &self.taggables)
            .field("without_routes", &self.without_routes)
            .finish_non_exhaustive()
    }
}

impl TagsServiceProvider {
    /// The provider, with no host models yet.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Registers the taggable model `M` under `alias`: its hard deletes clear its taggings (the
    /// PHP `HasTags` deletion hook), and the JSON API and `tags:repair` know it.
    #[must_use]
    pub fn taggable<M>(mut self, alias: &str) -> Self
    where
        M: Taggable,
        M::Key: Into<RefKey>,
    {
        self.taggables.push(HostModel::taggable::<M>(alias));
        self.listeners.push(Arc::new(|app: &mut Registrar| {
            app.events()
                .listen_at_dispatch(async |event: Event<Deleted<M>>| -> laravel::Result<()> {
                    let taggable = TaggableRef::of(&event.model)?;
                    crate::tags().await?.api().clear_deleted(&taggable).await?;
                    Ok(())
                });
        }));
        self
    }

    /// Registers the model `M` as a tag scope (a team, a workspace) under `alias`. Its
    /// [`SoftDeletable`](crate::SoftDeletable) impl says whether a trashed owner is hidden from the
    /// JSON API's `scope` parameter, as PHP's `SoftDeletes` scope hides it.
    #[must_use]
    pub fn scope<M: package_toolkit_for_rust_laravel::database::SoftDeletable>(mut self, alias: &str) -> Self {
        self.scopes.push(HostModel::scope::<M>(alias));
        self
    }

    /// Puts the JSON API behind the request guard `G` (API tokens, keys) instead of the session
    /// guard in the `web` group (the PHP `tags.routes.middleware` with `auth:<guard>`). Register
    /// `G` as a service, as `Authenticate::via` needs.
    #[must_use]
    pub fn guard<G: laravel::auth::RequestGuard>(mut self) -> Self {
        self.mount = Some(Arc::new(|app: &mut Registrar, config: &TagsConfig| {
            crate::http::register_via::<G>(app, config);
        }));
        self
    }

    /// Leaves the JSON API routes to the host even when `TAGS_ROUTES` is on: register them
    /// yourself with [`http::routes`](crate::http::routes) inside your own middleware group.
    #[must_use]
    pub const fn without_routes(mut self) -> Self {
        self.without_routes = true;
        self
    }
}

impl ServiceProvider for TagsServiceProvider {
    fn config(&self, config: &mut Config, env: &Env) {
        package_toolkit_for_rust_laravel::configure(config, env);
        config.discover(env!("CARGO_CRATE_NAME"), env);
    }

    fn register(&self, app: &mut Registrar) {
        app.discover(env!("CARGO_CRATE_NAME"));
        translation::register(NAMESPACE, &LANG);
        reference::register_default(app);
        let config = app.config().section::<TagsConfig>().clone();
        let registry = Arc::new(TagTypeRegistry::new());
        registry.register_hosts(
            aliased(&self.scopes, &config.scope_aliases()),
            aliased(&self.taggables, &config.taggable_aliases()),
        );
        app.instance_as(Arc::clone(&registry));
        app.instance_as(Arc::new(TagsManager::new(registry)) as Arc<dyn TagsApi>);
        for listen in &self.listeners {
            listen(app);
        }
        if config.run_migrations {
            app.migrations().add(migrations());
        }
        if config.routes_enabled && !self.without_routes {
            match &self.mount {
                Some(mount) => mount(app, &config),
                None => crate::http::register(app, &config),
            }
        }
    }

    // The trait's method is async; validating the config needs no I/O.
    #[allow(clippy::unused_async_trait_impl)]
    async fn boot(&self, app: &Container) -> laravel::Result<()> {
        app.config()
            .section::<TagsConfig>()
            .validate()
            .map_err(TagsError::InvalidConfiguration)?;
        Ok(())
    }
}

/// The registered models, plus a copy under every alias `TAGS_SCOPES` / `TAGS_TAGGABLES` gives a
/// registered morph name.
fn aliased(models: &[HostModel], aliases: &[(String, String)]) -> Vec<HostModel> {
    let mut all = models.to_vec();
    for (alias, morph) in aliases {
        if all.iter().any(|model| model.alias == *alias) {
            continue;
        }
        if let Some(model) = models.iter().find(|model| model.morph == *morph) {
            all.push(HostModel {
                alias: alias.clone(),
                ..model.clone()
            });
        }
    }
    all
}
