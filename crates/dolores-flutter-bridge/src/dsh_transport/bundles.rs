//! Translate an already-reviewed DSH installation into disposable mount rows.
use crate::plugin_bundles::{cache::Cache, manifests::DSH_ENTRYPOINT};
use dolores_core::{
    plugin_bundles::{ComponentKind, Ecosystem, Installation},
    skill_packages::validate_path,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{collections::BTreeSet, path::PathBuf};

const MAX_ROWS: usize = 32;
const MAX_PATCH_BYTES: usize = 128 * 1024;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MountPlan {
    installation: String,
    revision: u32,
    digest: String,
    receipt_digest: String,
    directory: PathBuf,
    name: String,
    version: String,
    rows: Vec<Row>,
    pub(crate) dependencies: Vec<MountedDependency>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct MountedDependency {
    pub name: String,
    pub installation: String,
    pub revision: u32,
    pub digest: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Insert {
    insert: Vec<Entry>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    id: String,
    name: String,
    #[serde(default)]
    config: Value,
}

#[derive(Debug, Serialize)]
struct Row {
    id: String,
    specifier: String,
    config: Value,
}

impl MountPlan {
    /// Prepare one installed version explicitly selected by the caller. The
    /// installation owner must retain it while the worker holds the mount.
    pub fn prepare(
        cache: &Cache,
        installation: &Installation,
        digest: &str,
    ) -> Result<Self, String> {
        installation.validate()?;
        if installation.ecosystem != Ecosystem::Dsh {
            return Err("The DSH host mounts only DSH installations.".into());
        }
        let snapshot = &installation
            .versions
            .iter()
            .find(|entry| entry.snapshot.digest == digest)
            .ok_or("Choose a retained DSH version.")?
            .snapshot;
        let manifest = &snapshot.manifest;
        let component = manifest
            .components
            .iter()
            .find(|entry| entry.kind == ComponentKind::Services && !entry.paths.is_empty())
            .ok_or("This DSH package has no reviewed bundle layer or root entrypoint.")?;
        let receipt_digest = cache.verified_receipt_digest(snapshot)?;
        let mut rows = Vec::new();
        let mut ids = BTreeSet::new();
        let mut total = 0usize;
        if component.name == DSH_ENTRYPOINT {
            rows.push(Row {
                id: "package".into(),
                specifier: manifest.name.clone(),
                config: Value::Null,
            });
        }
        let patches = if component.name == DSH_ENTRYPOINT {
            &[][..]
        } else {
            &component.paths
        };
        for patch in patches {
            let bytes = snapshot
                .resources
                .iter()
                .find(|resource| &resource.path == patch)
                .map(|resource| resource.bytes)
                .ok_or_else(|| format!("Missing DSH bundle patch {patch}."))?;
            total = total.saturating_add(bytes);
            if total > MAX_PATCH_BYTES {
                return Err("DSH bundle patch text exceeds 128 KiB.".into());
            }
            let bytes = cache.resource(snapshot, patch)?;
            let inserts: Vec<Insert> = serde_yaml_ng::from_slice(&bytes).map_err(|_| {
                format!("Unsupported DSH patch {patch}. This host accepts insert rows with literal config; replacing a host row or evaluating config requires another capability.")
            })?;
            for entry in inserts.into_iter().flat_map(|entry| entry.insert) {
                if rows.len() >= MAX_ROWS {
                    return Err("A DSH mount accepts at most 32 plugin rows.".into());
                }
                if entry.id.is_empty()
                    || entry.id.len() > 128
                    || !entry
                        .id
                        .bytes()
                        .all(|byte| byte.is_ascii_alphanumeric() || b"._-".contains(&byte))
                    || !ids.insert(entry.id.clone())
                {
                    return Err(format!("Invalid or duplicate DSH row identity in {patch}."));
                }
                rows.push(Row {
                    id: entry.id,
                    specifier: resolve_row(patch, &manifest.name, &entry.name)?,
                    config: entry.config,
                });
            }
        }
        if rows.is_empty() {
            return Err("The DSH bundle declares no plugin rows.".into());
        }
        Ok(Self {
            installation: installation.id.clone(),
            revision: installation.revision,
            digest: digest.into(),
            receipt_digest,
            directory: cache.payload_path(digest)?,
            name: manifest.name.clone(),
            version: manifest.version.clone(),
            rows,
            dependencies: vec![],
        })
    }
}

fn resolve_row(patch: &str, package: &str, name: &str) -> Result<String, String> {
    if name == package {
        return Ok(name.into());
    }
    if let Some(subpath) = name
        .strip_prefix(package)
        .and_then(|rest| rest.strip_prefix('/'))
    {
        validate_path(subpath)?;
        return Ok(name.into());
    }
    if name.starts_with("./") || name.starts_with("../") {
        let mut segments = patch.split('/').collect::<Vec<_>>();
        segments.pop();
        for piece in name.split('/') {
            match piece {
                "." => (),
                ".." => {
                    segments
                        .pop()
                        .ok_or("DSH plugin row escapes its installed bundle.")?;
                }
                _ => segments.push(piece),
            }
        }
        let joined = segments.join("/");
        validate_path(&joined)?;
        return Ok(format!("./{joined}"));
    }
    Err("DSH plugin rows must point to their own installed package or a relative module.".into())
}
