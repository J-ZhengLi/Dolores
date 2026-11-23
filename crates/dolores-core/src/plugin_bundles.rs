//! Ecosystem bundles are immutable collections, independent of one-skill ZIPs.
//! Inspection describes capabilities; it never grants executable authority.
use crate::skill_packages::{valid_digest, validate_path, Resource};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeSet;

// HC02 measured distributions: Superpowers 231 files / 1.5 MB expanded;
// Build Web Apps 138 / 0.4 MB; dsh-im 488 / 28.3 MB, largest file 10.1 MB.
// Keep these distinct from the existing single-skill ZIP allocations.
pub const MAX_ARCHIVE_BYTES: usize = 32 * 1024 * 1024;
pub const MAX_BUNDLE_BYTES: usize = 64 * 1024 * 1024;
pub const MAX_FILE_BYTES: usize = 16 * 1024 * 1024;
pub const MAX_ENTRIES: usize = 4096;
pub const MAX_MANIFEST_BYTES: usize = 256 * 1024;
pub const MAX_SKILLS: usize = 256;
pub const MAX_COMPONENTS: usize = 256;
pub const MAX_VERSIONS: usize = 16;
pub const MAX_INSTALLATIONS: usize = 32;
pub const MAX_RECORD_BYTES: usize = 32 * 1024 * 1024;

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Ecosystem {
    Codex,
    Dsh,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Skill {
    pub name: String,
    /// Bundle-relative SKILL.md; the original text stays in the immutable tree.
    pub path: String,
    pub description: String,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum ComponentKind {
    Skills,
    Hooks,
    Mcp,
    Apps,
    Services,
    Client,
    Build,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Support {
    /// Empty declarations need no runtime. This is not a workflow qualification.
    Empty,
    Unverified,
    Unavailable,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Component {
    pub kind: ComponentKind,
    pub name: String,
    pub paths: Vec<String>,
    /// The selected declaration, including explicit empty values. Never execute
    /// this just because it deserialized or another component is available.
    pub declaration: Value,
    pub support: Support,
    pub reason: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Dependency {
    pub kind: String,
    pub name: String,
    pub requirement: String,
    pub optional: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Manifest {
    pub schema: u32,
    pub ecosystem: Ecosystem,
    pub format: String,
    pub path: String,
    /// Chosen OpenAI settings source; portable root identity always wins.
    pub overlay: Option<String>,
    pub name: String,
    pub version: String,
    pub description: String,
    pub license: Option<String>,
    pub skills: Vec<Skill>,
    pub onboarding_skill: Option<String>,
    pub components: Vec<Component>,
    pub dependencies: Vec<Dependency>,
    /// Uninterpreted ecosystem fields stay inspectable, never become authority.
    pub metadata: Value,
}

fn text(value: &str, limit: usize, empty: bool) -> bool {
    (empty || !value.trim().is_empty())
        && value.len() <= limit
        && !value.chars().any(char::is_control)
}

pub fn valid_namespace(name: &str) -> bool {
    if let Some(scoped) = name.strip_prefix('@') {
        scoped.split_once('/').is_some_and(|(scope, package)| {
            crate::valid_skill_name(scope) && crate::valid_skill_name(package)
        })
    } else {
        crate::valid_skill_name(name)
    }
}

impl Manifest {
    pub fn validate(&self) -> Result<(), String> {
        validate_path(&self.path)?;
        if let Some(path) = &self.overlay {
            validate_path(path)?;
        }
        if self.schema != 1
            || !valid_namespace(&self.name)
            || (self.ecosystem == Ecosystem::Codex && !crate::valid_skill_name(&self.name))
            || !text(&self.version, 128, false)
            || !text(&self.description, 8192, true)
            || self.license.as_ref().is_some_and(|s| !text(s, 1024, false))
            || self.skills.len() > MAX_SKILLS
            || self.components.len() > MAX_COMPONENTS
            || self.dependencies.len() > MAX_COMPONENTS
            || !matches!(
                (self.ecosystem, self.format.as_str()),
                (
                    Ecosystem::Codex,
                    "codex-portable-2026-10" | "codex-legacy-fallback-2026-10"
                ) | (Ecosystem::Dsh, "dsh-package-2026-10")
            )
            || serde_json::to_vec(&self.metadata)
                .map_err(|_| "Invalid plugin metadata.")?
                .len()
                > MAX_MANIFEST_BYTES
        {
            return Err("Plugin metadata is invalid or exceeds its allocation. Review the selected manifest.".into());
        }
        let mut names = BTreeSet::new();
        let mut paths = BTreeSet::new();
        for skill in &self.skills {
            validate_path(&skill.path)?;
            if !crate::valid_skill_name(&skill.name)
                || skill.description.trim().is_empty()
                || skill.description.chars().count() > 1024
                || skill.description.contains('\0')
                || !skill.path.ends_with("/SKILL.md")
                || !names.insert(&skill.name)
                || !paths.insert(skill.path.to_lowercase())
            {
                return Err("Plugin skills have invalid or duplicate identities. Review their names and paths.".into());
            }
        }
        if self
            .onboarding_skill
            .as_ref()
            .is_some_and(|path| !self.skills.iter().any(|s| &s.path == path))
        {
            return Err(
                "The onboarding skill is not included in this plugin. Review its manifest path."
                    .into(),
            );
        }
        let mut components = BTreeSet::new();
        for component in &self.components {
            if !text(&component.name, 256, false)
                || !text(&component.reason, 2048, true)
                || component.paths.len() > MAX_COMPONENTS
                || !components.insert((format!("{:?}", component.kind), &component.name))
                || serde_json::to_vec(&component.declaration)
                    .map_err(|_| "Invalid component metadata.")?
                    .len()
                    > MAX_MANIFEST_BYTES
            {
                return Err("Plugin component metadata is invalid or duplicated.".into());
            }
            for path in &component.paths {
                validate_path(path)?;
            }
        }
        let mut dependencies = BTreeSet::new();
        for dependency in &self.dependencies {
            if !text(&dependency.kind, 64, false)
                || !text(&dependency.name, 256, false)
                || !text(&dependency.requirement, 1024, false)
                || !dependencies.insert((&dependency.kind, dependency.name.to_lowercase()))
            {
                return Err("Plugin dependencies are invalid or duplicated.".into());
            }
        }
        Ok(())
    }
}

/// Persisted receipt for the exact tree, before any build output or activation.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Snapshot {
    pub schema: u32,
    pub digest: String,
    pub manifest: Manifest,
    pub resources: Vec<Resource>,
    pub directories: Vec<String>,
}

impl Snapshot {
    pub fn validate(&self) -> Result<(), String> {
        self.manifest.validate()?;
        if self.schema != 1
            || !valid_digest(&self.digest)
            || self.resources.is_empty()
            || self.resources.len() + self.directories.len() > MAX_ENTRIES
        {
            return Err(
                "Plugin snapshot is invalid. Inspect or reinstall its original source.".into(),
            );
        }
        let mut paths = std::collections::BTreeMap::new();
        let mut total = 0usize;
        for resource in &self.resources {
            validate_path(&resource.path)?;
            if resource.bytes > MAX_FILE_BYTES
                || !valid_digest(&resource.digest)
                || paths.insert(resource.path.to_lowercase(), false).is_some()
            {
                return Err("Plugin resource identity is invalid or duplicated.".into());
            }
            total = total
                .checked_add(resource.bytes)
                .ok_or("Plugin size overflow.")?;
        }
        for path in &self.directories {
            validate_path(path)?;
            if paths.insert(path.to_lowercase(), true).is_some() {
                return Err("Plugin directories collide with other resources.".into());
            }
        }
        let directories: BTreeSet<_> = self.directories.iter().map(String::as_str).collect();
        for path in self
            .resources
            .iter()
            .map(|r| r.path.as_str())
            .chain(directories.iter().copied())
        {
            let mut parent = path.rsplit_once('/').map(|(p, _)| p);
            while let Some(path) = parent {
                if !directories.contains(path) {
                    return Err("Plugin parent directory is missing or differs in case.".into());
                }
                parent = path.rsplit_once('/').map(|(p, _)| p);
            }
        }
        if total > MAX_BUNDLE_BYTES
            || !self.resources.iter().any(|r| r.path == self.manifest.path)
            || self
                .manifest
                .skills
                .iter()
                .any(|s| !self.resources.iter().any(|r| r.path == s.path))
        {
            return Err(
                "Plugin resources exceed their allocation or omit a declared skill or manifest."
                    .into(),
            );
        }
        Ok(())
    }
}

/// Resolve a skill's relative reference within the same immutable bundle.
/// Sibling skills/resources are valid; escaping the bundle is never valid.
pub fn resolve_resource(skill_path: &str, reference: &str) -> Result<String, String> {
    validate_path(skill_path)?;
    if !skill_path.ends_with("/SKILL.md")
        || reference.is_empty()
        || reference.len() > 1024
        || reference.starts_with('/')
        || reference.contains('\\')
    {
        return Err("Choose a relative plugin resource path.".into());
    }
    let mut parts = skill_path.split('/').collect::<Vec<_>>();
    parts.pop();
    for part in reference.split('/') {
        match part {
            "." => {}
            ".." => {
                parts
                    .pop()
                    .ok_or("Resource path escapes its plugin bundle.")?;
            }
            "" => return Err("Resource path contains an empty component.".into()),
            _ => parts.push(part),
        }
    }
    let path = parts.join("/");
    validate_path(&path)?;
    Ok(path)
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum SourceKind {
    Directory,
    Archive,
    Repository,
    Package,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Source {
    pub kind: SourceKind,
    /// Explicitly chosen path or public source URL. Never an authentication value.
    pub location: String,
    pub revision: Option<String>,
    pub subdirectory: Option<String>,
    pub archive_digest: Option<String>,
}
impl Source {
    pub fn validate(&self) -> Result<(), String> {
        if !text(&self.location, 4096, false)
            || self.revision.as_ref().is_some_and(|v| !text(v, 128, false))
            || self
                .archive_digest
                .as_ref()
                .is_some_and(|v| !valid_digest(v))
        {
            return Err("Plugin source identity is invalid. Choose the exact source again.".into());
        }
        if let Some(path) = &self.subdirectory {
            validate_path(path)?;
        }
        match self.kind {
            SourceKind::Directory | SourceKind::Archive => {
                if !std::path::Path::new(&self.location).is_absolute()
                    || self.revision.is_some()
                    || (self.kind == SourceKind::Directory
                        && (self.archive_digest.is_some() || self.subdirectory.is_some()))
                    || (self.kind == SourceKind::Archive && self.archive_digest.is_none())
                {
                    return Err("Local plugin sources need an absolute path and archives need their original digest.".into());
                }
            }
            SourceKind::Repository | SourceKind::Package => {
                if !self.location.starts_with("https://")
                    || self
                        .location
                        .strip_prefix("https://")
                        .and_then(|url| url.split('/').next())
                        .is_none_or(|host| host.is_empty() || host.contains('@'))
                    || self.location.contains(['?', '#', '\\'])
                    || self.revision.is_none()
                    || self.archive_digest.is_none()
                    || (self.kind == SourceKind::Repository
                        && !self.revision.as_ref().is_some_and(|v| {
                            v.len() == 40
                                && v.bytes()
                                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
                        }))
                {
                    return Err("Remote plugin sources need an HTTPS URL without credentials, an exact revision and a verified archive digest.".into());
                }
            }
        }
        if self.kind == SourceKind::Package
            && !self.revision.as_ref().is_some_and(|version| {
                let release = version.split(['-', '+']).next().unwrap_or("");
                let parts: Vec<_> = release.split('.').collect();
                parts.len() == 3
                    && parts
                        .iter()
                        .all(|p| !p.is_empty() && p.bytes().all(|c| c.is_ascii_digit()))
                    && version
                        .bytes()
                        .all(|c| c.is_ascii_alphanumeric() || b".-+".contains(&c))
            })
        {
            return Err(
                "Package sources need an exact numeric version, not a tag or version range.".into(),
            );
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BuildReceipt {
    pub input_digest: String,
    pub runtime_digest: String,
    pub node_version: String,
    pub script: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Version {
    pub snapshot: Snapshot,
    pub source: Source,
    pub installed_at: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub build: Option<BuildReceipt>,
}
impl Version {
    pub fn validate(&self) -> Result<(), String> {
        self.snapshot.validate()?;
        self.source.validate()?;
        if let Some(build) = &self.build {
            validate_path(&build.script)?;
            if self.snapshot.manifest.ecosystem != Ecosystem::Dsh
                || !valid_digest(&build.input_digest)
                || !valid_digest(&build.runtime_digest)
                || build.input_digest == self.snapshot.digest
                || !text(&build.node_version, 128, false)
                || !self
                    .snapshot
                    .resources
                    .iter()
                    .any(|resource| resource.path == build.script)
            {
                return Err(
                    "Plugin build receipt contains an invalid source or runtime identity.".into(),
                );
            }
        }
        if self.installed_at < 0 {
            return Err("Plugin installation time is invalid.".into());
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Installation {
    pub schema: u32,
    pub id: String,
    pub root: String,
    pub namespace: String,
    pub ecosystem: Ecosystem,
    pub revision: u32,
    pub enabled: bool,
    pub active_digest: Option<String>,
    pub disabled_skills: BTreeSet<String>,
    /// Old versions remain available for rollback; no automatic eviction.
    pub versions: Vec<Version>,
}
impl Installation {
    pub fn validate(&self) -> Result<(), String> {
        if self.schema != 1
            || !text(&self.id, 128, false)
            || !valid_namespace(&self.namespace)
            || self.revision == 0
            || self.versions.is_empty()
            || self.versions.len() > MAX_VERSIONS
            || (self.enabled && self.active_digest.is_none())
            || self.disabled_skills.len() > MAX_SKILLS
            || self
                .disabled_skills
                .iter()
                .any(|s| !crate::valid_skill_name(s))
            || (self.root != crate::skill_packages::GLOBAL_ROOT
                && !std::path::Path::new(&self.root).is_absolute())
            || !text(&self.root, 4096, false)
        {
            return Err(
                "Plugin installation is invalid. Inspect its retained versions before changing it."
                    .into(),
            );
        }
        let mut versions = BTreeSet::new();
        for version in &self.versions {
            version.validate()?;
            if version.snapshot.manifest.name != self.namespace
                || version.snapshot.manifest.ecosystem != self.ecosystem
                || !versions.insert(&version.snapshot.digest)
            {
                return Err(
                    "Plugin installation versions disagree or duplicate an identity.".into(),
                );
            }
        }
        if self
            .active_digest
            .as_ref()
            .is_some_and(|digest| !versions.contains(digest))
        {
            return Err(
                "Active plugin version is not retained. Select an installed version.".into(),
            );
        }
        Ok(())
    }
    pub fn active(&self) -> Option<&Version> {
        self.active_digest
            .as_ref()
            .and_then(|digest| self.versions.iter().find(|v| &v.snapshot.digest == digest))
    }
}

/// A run keeps these bytes even if the installation is disabled, upgraded or
/// removed. The corresponding persistent pin prevents its files being collected.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Binding {
    pub installation: String,
    pub revision: u32,
    pub root: String,
    pub namespace: String,
    pub version: Version,
    pub disabled_skills: BTreeSet<String>,
}
impl Binding {
    pub fn validate(&self) -> Result<(), String> {
        self.version.validate()?;
        if !text(&self.installation, 128, false)
            || self.revision == 0
            || self.namespace != self.version.snapshot.manifest.name
            || !text(&self.root, 4096, false)
            || (self.root != crate::skill_packages::GLOBAL_ROOT
                && !std::path::Path::new(&self.root).is_absolute())
            || self.disabled_skills.len() > MAX_SKILLS
            || self
                .disabled_skills
                .iter()
                .any(|s| !crate::valid_skill_name(s))
        {
            return Err("Pinned plugin identity is invalid. Keep progress and start a fresh run after inspecting Plugins.".into());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sibling_resources_stay_inside_the_bundle() {
        assert_eq!(
            resolve_resource("skills/first/SKILL.md", "../second/SKILL.md").unwrap(),
            "skills/second/SKILL.md"
        );
        assert_eq!(
            resolve_resource("skills/first/SKILL.md", "../../shared/check.md").unwrap(),
            "shared/check.md"
        );
        for path in [
            "../../../private",
            "/absolute",
            "C:/private",
            "../NUL.txt",
            "a\\b",
            "./x/../../../..",
            "//server",
        ] {
            assert!(
                resolve_resource("skills/first/SKILL.md", path).is_err(),
                "{path}"
            );
        }
    }
}
