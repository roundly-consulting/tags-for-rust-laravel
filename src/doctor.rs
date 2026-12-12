//! The health check behind `tags:doctor` (the PHP `Doctor`): types, limits, trees, slug indexes,
//! locales, host keys, scopes, counts and orphans.

use laravel::db::{self, col};
use laravel::model::Model;
use translatable_for_rust_laravel::TranslatableApi;

use crate::actions::RepairTags;
use crate::config::TagsConfig;
use crate::data::{DoctorFinding, RepairOptions};
use crate::enums::FindingSeverity;
use crate::error::TagsError;
use crate::hosts::{HostModel, Hosts};
use crate::keys;
use crate::models::Tag;
use crate::names;
use crate::support::{scope_key, taggings};
use crate::types::{TagType, TagTypeRegistry};

/// Rows the scope check reads per page.
const PAGE: u64 = 500;

/// The doctor. Run it with [`run`](Self::run); `tags:doctor` prints its findings.
#[derive(Debug, Clone, Copy, Default)]
pub struct Doctor;

#[derive(Default)]
struct Findings(Vec<DoctorFinding>);

impl Findings {
    fn error(&mut self, section: &str, message: impl Into<String>) {
        self.push(FindingSeverity::Error, section, message.into());
    }

    fn warning(&mut self, section: &str, message: impl Into<String>) {
        self.push(FindingSeverity::Warning, section, message.into());
    }

    fn push(&mut self, severity: FindingSeverity, section: &str, message: String) {
        self.0.push(DoctorFinding {
            severity,
            section: section.to_owned(),
            message,
        });
    }
}

#[derive(db::FromRow)]
struct TypeRow {
    #[db(rename = "type")]
    tag_type: String,
}

#[derive(db::FromRow)]
struct GroupRow {
    aggregate: i64,
}

#[derive(db::FromRow)]
struct ScopedRow {
    taggable_type: String,
    taggable_id: crate::keys::HostKey,
    scope_key: String,
    #[db(rename = "type")]
    tag_type: String,
}

fn safely(registry: &TagTypeRegistry, name: &str) -> Option<std::sync::Arc<TagType>> {
    registry.find(name).ok().flatten()
}

fn live_tag_keys() -> db::Builder {
    db::table("tags").select(["id"]).filter(col("deleted_at").is_null())
}

impl Doctor {
    /// Every finding, errors and warnings, in the PHP twin's order. `counts` also compares each
    /// usage count with its taggings.
    ///
    /// # Errors
    ///
    /// A database failure.
    pub async fn run(&self, counts: bool) -> Result<Vec<DoctorFinding>, TagsError> {
        let tags = crate::tags().await?;
        let registry = tags.registry().clone();
        let hosts = registry.hosts();
        let mut findings = Findings::default();
        Self::types(&registry, &mut findings).await?;
        Self::limits(&registry, &mut findings).await?;
        Self::trees(&registry, &mut findings).await?;
        Self::indexes(&mut findings).await?;
        Self::locales(&mut findings);
        Self::key_types(&hosts, &mut findings);
        Self::scopes(&registry, &hosts, &mut findings).await?;
        let report = RepairTags::new()
            .execute(RepairOptions {
                paths: false,
                scope_keys: false,
                counts,
                orphans: true,
                tag_type: None,
                dry_run: true,
            })
            .await?;
        if report.counts > 0 {
            findings.warning(
                "counts",
                format!(
                    "{} tag(s) have a usage count that does not match their taggings: run tags:repair --counts.",
                    report.counts
                ),
            );
        }
        if report.orphans > 0 {
            findings.warning(
                "orphans",
                format!(
                    "{} tagging(s) point at a model that no longer exists: run tags:repair --orphans.",
                    report.orphans
                ),
            );
        }
        if report.trashed_taggings > 0 {
            findings.error(
                "trashed",
                format!(
                    "{} tagging(s) point at deleted tags: run tags:repair --orphans.",
                    report.trashed_taggings
                ),
            );
        }
        for morph in &report.unresolvable_types {
            findings.error(
                "orphans",
                format!("Taggings name the taggable type [{morph}], which is no registered model."),
            );
        }
        let config = TagsConfig::current();
        if config.routes_enabled && !config.routes_auth {
            findings.warning(
                "routes",
                "The JSON API is on without authentication (TAGS_ROUTES_AUTH=false).",
            );
        }
        Ok(findings.0)
    }

    async fn types(registry: &TagTypeRegistry, findings: &mut Findings) -> Result<(), TagsError> {
        let defined = registry.names();
        let stored: Vec<TypeRow> = db::table("tags")
            .select(["type"])
            .distinct()
            .order_by("type")
            .get()
            .await?;
        for row in stored {
            if !defined.contains(&row.tag_type) {
                findings.error("types", format!("Tags of the undefined type [{}] exist.", row.tag_type));
            }
        }
        for name in registry.orphan_adjustments() {
            findings.error(
                "types",
                format!("extend() or TAGS_OVERRIDES adjusts [{name}], which no one defines."),
            );
        }
        for name in &defined {
            if let Err(error) = registry.resolve(name) {
                findings.error("types", error.to_string());
            }
        }
        Ok(())
    }

    async fn limits(registry: &TagTypeRegistry, findings: &mut Findings) -> Result<(), TagsError> {
        for name in registry.names() {
            let Some(tag_type) = safely(registry, &name) else {
                continue;
            };
            let Some(max) = tag_type.max else {
                continue;
            };
            let groups: Vec<GroupRow> = db::table("taggables")
                .select([col("tag_id").count().alias("aggregate")])
                .filter(col("type").eq(name.clone()))
                .filter(col("tag_id").is_in(live_tag_keys()))
                .group_by(["taggable_type", "taggable_id"])
                .get()
                .await?;
            let over = groups.iter().filter(|group| group.aggregate > max).count();
            if over > 0 {
                findings.error(
                    "limits",
                    format!("{over} model(s) carry more [{name}] tags than its max of {max}."),
                );
            }
        }
        Ok(())
    }

    async fn trees(registry: &TagTypeRegistry, findings: &mut Findings) -> Result<(), TagsError> {
        for name in registry.names() {
            let Some(tag_type) = safely(registry, &name) else {
                continue;
            };
            if !tag_type.hierarchical
                && Tag::query()
                    .filter(Tag::tag_type.eq(name.clone()))
                    .filter(Tag::parent_id.is_not_null())
                    .exists()
                    .await?
            {
                findings.error("trees", format!("Tags of the flat type [{name}] have parents."));
            }
            if let Some(max_depth) = tag_type.max_depth {
                let deep = Tag::query()
                    .filter(Tag::live())
                    .filter(Tag::tag_type.eq(name.clone()))
                    .filter(Tag::depth.gt(max_depth))
                    .count()
                    .await?;
                if deep > 0 {
                    findings.error(
                        "trees",
                        format!("{deep} tag(s) of [{name}] sit deeper than its max depth of {max_depth}."),
                    );
                }
            }
        }
        let report = RepairTags::new()
            .execute(RepairOptions {
                paths: true,
                scope_keys: true,
                counts: false,
                orphans: false,
                tag_type: None,
                dry_run: true,
            })
            .await?;
        if report.paths > 0 {
            findings.error(
                "trees",
                format!(
                    "{} tag(s) have a path or depth that does not match their parents: run tags:repair --paths.",
                    report.paths
                ),
            );
        }
        if report.cycles > 0 {
            findings.error(
                "trees",
                format!(
                    "{} tag(s) sit in a parent cycle: fix their parent_id by hand.",
                    report.cycles
                ),
            );
        }
        let orphaned = Tag::query()
            .filter(Tag::live())
            .filter(
                col("tags.parent_id").is_in(db::table("tags").select(["id"]).filter(col("deleted_at").is_not_null())),
            )
            .count()
            .await?;
        if orphaned > 0 {
            findings.warning(
                "trees",
                format!("{orphaned} live tag(s) sit under a deleted parent: restore the parent or move them."),
            );
        }
        if report.scope_keys > 0 {
            findings.error(
                "scopes",
                format!(
                    "{} tag(s) have a scope key that does not match their scope: run tags:repair --scope-keys.",
                    report.scope_keys
                ),
            );
        }
        Ok(())
    }

    async fn indexes(findings: &mut Findings) -> Result<(), TagsError> {
        let connection = db::default_connection()?;
        for locale in names::locales() {
            let index = sluggable_for_rust_laravel::index_name("tags", "slug", Some(&locale));
            if !connection.schema().has_index("tags", index.as_str()).await? {
                findings.error(
                    "indexes",
                    format!("No unique slug index for the locale [{locale}]: run tags:indexes."),
                );
            }
        }
        Ok(())
    }

    fn locales(findings: &mut Findings) {
        let translatable = names::translatable();
        let supported = translatable.supported();
        let current = translatable.current_locale();
        if !supported.contains(&current) {
            findings.error(
                "locales",
                format!(
                    "The app locale [{current}] is not one of the supported locales (translatable.locales): tagging by name fails until you add it."
                ),
            );
        }
        if let Some(fallback) = translatable.fallback_locale()
            && !supported.contains(&fallback)
        {
            findings.warning(
                "locales",
                format!(
                    "The fallback locale [{fallback}] (translatable.fallback_locale) is not one of the supported locales (translatable.locales): names never fall back to it."
                ),
            );
        }
    }

    fn key_types(hosts: &Hosts, findings: &mut Findings) {
        let mut seen: Vec<&str> = Vec::new();
        for model in hosts.scopes.iter().chain(hosts.taggables.iter()) {
            if seen.contains(&model.morph.as_str()) {
                continue;
            }
            seen.push(&model.morph);
            if model.key_kind != keys::host_key_type() {
                findings.error(
                    "keys",
                    format!(
                        "{} is keyed by {}, but tags.key_type is {}.",
                        model.basename,
                        model.key_kind,
                        keys::host_key_type()
                    ),
                );
            }
            if model.connection != Tag::META.connection {
                findings.warning(
                    "connections",
                    format!(
                        "{} uses another database connection than the tags tables; the query scopes need one connection.",
                        model.basename
                    ),
                );
            }
        }
    }

    async fn scopes(registry: &TagTypeRegistry, hosts: &Hosts, findings: &mut Findings) -> Result<(), TagsError> {
        let mut outside = 0_u64;
        let mut broken: Vec<(String, Vec<crate::keys::HostKey>)> = Vec::new();
        let mut offset = 0;
        loop {
            let rows: Vec<ScopedRow> = db::table("taggables")
                .join("tags", col("tags.id").eq(col("taggables.tag_id")))
                .select([
                    "taggables.taggable_type",
                    "taggables.taggable_id",
                    "tags.scope_key",
                    "tags.type",
                ])
                .filter(col("tags.scope_key").ne(scope_key::GLOBAL))
                .filter(col("tags.deleted_at").is_null())
                .order_by("taggables.taggable_type")
                .order_by("taggables.taggable_id")
                .order_by("taggables.tag_id")
                .offset(offset)
                .limit(PAGE)
                .get()
                .await?;
            let count = rows.len();
            outside += Self::outside_scope(registry, hosts, &mut broken, &rows).await?;
            if (count as u64) < PAGE {
                break;
            }
            offset += PAGE;
        }
        if outside > 0 {
            findings.warning(
                "scopes",
                format!(
                    "{outside} tagging(s) sit outside their model's current scope; the next sync of that type drops them."
                ),
            );
        }
        for (model, ids) in broken {
            findings.error(
                "scopes",
                format!(
                    "{} model(s) of [{model}] have a tag_scope() that is not a saved model whose key fits tags.key_type.",
                    ids.len()
                ),
            );
        }
        Ok(())
    }

    async fn outside_scope(
        registry: &TagTypeRegistry,
        hosts: &Hosts,
        broken: &mut Vec<(String, Vec<crate::keys::HostKey>)>,
        rows: &[ScopedRow],
    ) -> Result<u64, TagsError> {
        let mut outside = 0;
        let mut morphs: Vec<&str> = rows.iter().map(|row| row.taggable_type.as_str()).collect();
        morphs.dedup();
        for morph in morphs {
            let Some(HostModel {
                loader: Some(loader),
                basename,
                ..
            }) = hosts.taggable_by_morph(morph)
            else {
                continue;
            };
            let group: Vec<&ScopedRow> = rows.iter().filter(|row| row.taggable_type == morph).collect();
            let mut ids: Vec<crate::keys::HostKey> = group.iter().map(|row| row.taggable_id).collect();
            ids.dedup();
            let models = loader(ids).await?;
            for row in group {
                let Some(model) = models.iter().find(|model| model.id == row.taggable_id) else {
                    continue;
                };
                let Some(tag_type) = safely(registry, &row.tag_type) else {
                    continue;
                };
                match taggings::candidate_scope_keys(model, &tag_type) {
                    Ok(candidates) => {
                        if !candidates.contains(&row.scope_key) {
                            outside += 1;
                        }
                    }
                    Err(_) => match broken.iter_mut().find(|(name, _)| name == basename) {
                        Some((_, ids)) => {
                            if !ids.contains(&row.taggable_id) {
                                ids.push(row.taggable_id);
                            }
                        }
                        None => broken.push((basename.clone(), vec![row.taggable_id])),
                    },
                }
            }
        }
        Ok(outside)
    }
}
