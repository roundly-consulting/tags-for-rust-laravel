//! The console commands, with the PHP twin's names, options and output.

use laravel::console::{Console, command};
use serde::Serialize;

use crate::data::RepairOptions;
use crate::doctor::Doctor;
use crate::enums::{FindingSeverity, TypeSource};
use crate::types::TagType;

/// JSON as PHP's `JSON_PRETTY_PRINT | JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE` writes it.
fn pretty(value: &impl Serialize) -> String {
    let mut out = Vec::new();
    let formatter = serde_json::ser::PrettyFormatter::with_indent(b"    ");
    let mut serializer = serde_json::Serializer::with_formatter(&mut out, formatter);
    if value.serialize(&mut serializer).is_err() {
        return String::new();
    }
    String::from_utf8(out).unwrap_or_default()
}

#[derive(Serialize)]
struct Described {
    name: String,
    label: String,
    hierarchy: String,
    max: String,
    creation: &'static str,
    slugs: &'static str,
    scopes: &'static str,
    models: Vec<String>,
    api: &'static str,
    source: String,
    overrides: String,
}

fn describe(tag_type: &TagType) -> Described {
    let mut hierarchy = "flat".to_owned();
    if tag_type.hierarchical {
        hierarchy = format!("tree, depth {}", tag_type.max_depth.unwrap_or_default());
        if tag_type.is_clamped() {
            hierarchy = format!(
                "{hierarchy} (clamped from {})",
                tag_type.declared_max_depth.unwrap_or_default()
            );
        }
    }
    Described {
        name: tag_type.name.clone(),
        label: tag_type.label(),
        hierarchy,
        max: tag_type
            .max
            .map_or_else(|| "unlimited".to_owned(), |max| max.to_string()),
        creation: if tag_type.curated { "curated" } else { "free-form" },
        slugs: if tag_type.stable_slugs {
            "stable"
        } else {
            "follow the name"
        },
        scopes: if tag_type.global_only {
            "global only"
        } else {
            "scoped and global"
        },
        models: tag_type.on.clone(),
        api: if tag_type.private { "private" } else { "public" },
        source: match tag_type.source {
            TypeSource::Code => tag_type.definer.clone().unwrap_or_else(|| "code".to_owned()),
            TypeSource::Config => "TAGS_TYPES".to_owned(),
            TypeSource::Default => "default".to_owned(),
        },
        overrides: if tag_type.applied.is_empty() {
            "-".to_owned()
        } else {
            tag_type.applied.join(", ")
        },
    }
}

/// List every tag type with its rules and where it was defined.
#[command("tags:types")]
pub async fn types(
    /// Print the types as JSON
    #[arg(long)]
    json: bool,
    console: &mut Console,
) -> laravel::Result<u8> {
    let described: Vec<Described> = crate::tags()
        .await?
        .types()?
        .iter()
        .map(|tag_type| describe(tag_type))
        .collect();
    if json {
        console.line(pretty(&described));
        return Ok(0);
    }
    if described.is_empty() {
        console.info("No tag types are defined.");
        return Ok(0);
    }
    let rows: Vec<[String; 11]> = described
        .into_iter()
        .map(|row| {
            [
                row.name,
                row.label,
                row.hierarchy,
                row.max,
                row.creation.to_owned(),
                row.slugs.to_owned(),
                row.scopes.to_owned(),
                if row.models.is_empty() {
                    "any".to_owned()
                } else {
                    row.models.join(", ")
                },
                row.api.to_owned(),
                row.source,
                row.overrides,
            ]
        })
        .collect();
    console.table(
        [
            "Name",
            "Label",
            "Hierarchy",
            "Max",
            "Creation",
            "Slugs",
            "Scopes",
            "Models",
            "API",
            "Source",
            "Overrides",
        ],
        rows,
    );
    Ok(0)
}

/// Check tag types, trees, scopes, indexes, locales, key types and counts.
#[command("tags:doctor")]
pub async fn doctor(
    /// Also compare every usage count with its taggings
    #[arg(long)]
    counts: bool,
    /// Print the findings as JSON
    #[arg(long)]
    json: bool,
    console: &mut Console,
) -> laravel::Result<u8> {
    #[derive(Serialize)]
    struct Row<'a> {
        severity: &'a str,
        section: &'a str,
        message: &'a str,
    }
    let findings = Doctor.run(counts).await?;
    let errors = findings
        .iter()
        .any(|finding| finding.severity == FindingSeverity::Error);
    if json {
        let rows: Vec<Row<'_>> = findings
            .iter()
            .map(|finding| Row {
                severity: finding.severity.as_str(),
                section: &finding.section,
                message: &finding.message,
            })
            .collect();
        console.line(pretty(&rows));
    } else if findings.is_empty() {
        console.info("No problems found.");
    } else {
        let rows: Vec<[String; 3]> = findings
            .iter()
            .map(|finding| {
                [
                    finding.severity.as_str().to_owned(),
                    finding.section.clone(),
                    finding.message.clone(),
                ]
            })
            .collect();
        console.table(["Severity", "Section", "Finding"], rows);
    }
    Ok(u8::from(errors))
}

/// Create the unique slug indexes the supported locales need on the tags table (the PHP
/// `sluggable:indexes` on the tag model; the tag model isn't a sluggable model here).
#[command("tags:indexes")]
pub async fn indexes(
    /// Print the DDL, execute nothing
    #[arg(long)]
    dry_run: bool,
    console: &mut Console,
) -> laravel::Result<u8> {
    let (created, statements, present) = crate::support::slugs::ensure_indexes(dry_run).await?;
    for statement in &statements {
        console.line(format!("{statement};"));
    }
    console.info(format!(
        "{} {} index(es), {present} already present.",
        if dry_run { "Would create" } else { "Created" },
        created.len(),
    ));
    Ok(0)
}

/// Repair tag paths, scope keys, usage counts and orphan taggings.
#[command("tags:repair")]
#[allow(clippy::fn_params_excessive_bools)] // One flag per PHP option.
pub async fn repair(
    /// Recompute tree paths and depths
    #[arg(long)]
    paths: bool,
    /// Recompute scope keys
    #[arg(long)]
    scope_keys: bool,
    /// Recount usage counts
    #[arg(long)]
    counts: bool,
    /// Delete taggings whose model or tag is gone
    #[arg(long)]
    orphans: bool,
    /// Only tags of this type
    #[arg(long = "type")]
    tag_type: Option<String>,
    /// Report without writing
    #[arg(long)]
    dry_run: bool,
    console: &mut Console,
) -> laravel::Result<u8> {
    let all = !(paths || scope_keys || counts || orphans);
    let report = crate::tags()
        .await?
        .repair(RepairOptions {
            paths: all || paths,
            scope_keys: all || scope_keys,
            counts: all || counts,
            orphans: all || orphans,
            tag_type: tag_type.filter(|name| !name.is_empty()),
            dry_run,
        })
        .await?;
    console.table(
        ["Repair", if report.dry_run { "Would fix" } else { "Fixed" }],
        [
            ["paths".to_owned(), report.paths.to_string()],
            ["cycles (left alone)".to_owned(), report.cycles.to_string()],
            ["scope keys".to_owned(), report.scope_keys.to_string()],
            ["orphan taggings".to_owned(), report.orphans.to_string()],
            [
                "taggings on deleted tags".to_owned(),
                report.trashed_taggings.to_string(),
            ],
            ["usage counts".to_owned(), report.counts.to_string()],
        ],
    );
    for morph in &report.unresolvable_types {
        console.warn(format!(
            "Taggings of [{morph}] were left alone: it is no registered model."
        ));
    }
    Ok(0)
}
