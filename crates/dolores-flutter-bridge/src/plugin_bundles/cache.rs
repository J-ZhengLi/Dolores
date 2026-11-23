//! Atomic, content-addressed publication using the existing package capability IO.
//! Failed stages remain separately inspectable; they never become active content.
use super::{inspect, Inspected, Tree};
use crate::skill_packages::bundles::{read, strict, write_new};
use cap_std::fs::Dir;
use dolores_core::{
    plugin_bundles::*,
    skill_packages::{valid_digest, Resource},
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
};
use tokio_util::sync::CancellationToken;

const MAX_RECEIPT_BYTES: usize = 2 * 1024 * 1024;
const MAX_CACHED_VERSIONS: usize = 512;
const MAX_FAILED_STAGES: usize = 32;
fn error(source: impl std::fmt::Debug) -> String {
    format!("Plugin storage is unavailable or changed ({source:?}). Retained files remain; inspect plugin details and retry explicitly.")
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Receipt {
    schema: u32,
    digest: String,
    resources: Vec<Resource>,
    directories: Vec<String>,
}
impl From<&Snapshot> for Receipt {
    fn from(value: &Snapshot) -> Self {
        Self {
            schema: 1,
            digest: value.digest.clone(),
            resources: value.resources.clone(),
            directories: value.directories.clone(),
        }
    }
}

pub struct Cache {
    root: PathBuf,
    content: Dir,
    archives: Dir,
    staging: Dir,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Recovery {
    pub stage: String,
    pub regular_file: bool,
    pub files: Vec<Resource>,
    pub directories: Vec<String>,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) enum CachedKind {
    Content,
    Archive,
}

fn stage_name(name: &str) -> Result<(), String> {
    let valid = ["stage-", "download-", "archive-", "build-"]
        .iter()
        .any(|prefix| {
            name.strip_prefix(prefix)
                .is_some_and(|id| uuid::Uuid::parse_str(id).is_ok())
        });
    if !valid {
        return Err("Choose an exact retained plugin installation attempt.".into());
    }
    Ok(())
}

impl Cache {
    pub fn open(profile: &Path) -> Result<Self, String> {
        let profile = std::fs::canonicalize(profile).map_err(error)?;
        let owner = Dir::open_ambient_dir(&profile, cap_std::ambient_authority()).map_err(error)?;
        let root = strict(&owner, "plugin-bundles", true)?;
        Ok(Self {
            root: profile.join("plugin-bundles"),
            content: strict(&root, "content", true)?,
            archives: strict(&root, "archives", true)?,
            staging: strict(&root, "staging", true)?,
        })
    }

    pub fn payload_path(&self, digest: &str) -> Result<PathBuf, String> {
        if !valid_digest(digest) {
            return Err("Choose an exact plugin content digest.".into());
        }
        Ok(self.root.join("content").join(digest).join("payload"))
    }

    #[cfg(windows)]
    pub(crate) fn verified_receipt_digest(&self, snapshot: &Snapshot) -> Result<String, String> {
        self.verify(snapshot)?;
        // Derive the expected bytes from the installation snapshot, independent
        // of any subsequent change to the on-disk receipt.
        let bytes = serde_json::to_vec(&Receipt::from(snapshot)).map_err(error)?;
        Ok(format!("{:x}", Sha256::digest(bytes)))
    }

    pub fn retained_stages(&self) -> Result<Vec<String>, String> {
        names(&self.staging, MAX_FAILED_STAGES)
    }

    pub(super) fn retained_resources(&self, kind: CachedKind) -> Result<Vec<String>, String> {
        Ok(names(self.cached(kind), MAX_CACHED_VERSIONS)?
            .into_iter()
            .filter(|name| valid_digest(name))
            .collect())
    }

    fn cached(&self, kind: CachedKind) -> &Dir {
        match kind {
            CachedKind::Content => &self.content,
            CachedKind::Archive => &self.archives,
        }
    }

    pub(super) fn review_unused(&self, kind: CachedKind, digest: &str) -> Result<Recovery, String> {
        if !valid_digest(digest) {
            return Err("Choose an exact retained plugin resource.".into());
        }
        let directory = self.cached(kind);
        let review = Self::review_entry(directory, digest)?;
        match kind {
            CachedKind::Archive => {
                self.archive(digest)?;
            }
            CachedKind::Content => {
                let bundle = strict(directory, digest, false)?;
                if names(&bundle, 3)? != ["payload", "receipt.json"] {
                    return Err(
                        "Retained plugin contains unknown files. Its contents were preserved."
                            .into(),
                    );
                }
                let receipt: Receipt =
                    serde_json::from_slice(&read(&bundle, "receipt.json", MAX_RECEIPT_BYTES)?)
                        .map_err(error)?;
                let payload = strict(&bundle, "payload", false)?;
                let mut tree = Tree::default();
                Tree::walk(&payload, "", &mut tree, false)?;
                if receipt.schema != 1
                    || receipt.digest != digest
                    || tree.digest() != digest
                    || tree.resources() != receipt.resources
                    || tree.directories() != receipt.directories
                {
                    return Err(
                        "Retained plugin content or receipt changed. Its contents were preserved."
                            .into(),
                    );
                }
            }
        }
        if Self::review_entry(directory, digest)? != review {
            return Err(
                "Retained plugin files changed during inspection. Review them again.".into(),
            );
        }
        Ok(review)
    }

    pub(super) fn remove_unused(&self, kind: CachedKind, review: &Recovery) -> Result<(), String> {
        if self.review_unused(kind, &review.stage)? != *review {
            return Err(
                "Retained plugin files changed after inspection. Review them again.".into(),
            );
        }
        Self::remove_entry(self.cached(kind), review)
    }

    #[cfg(windows)]
    pub(super) fn build_stage(&self) -> Result<(String, PathBuf, Dir), String> {
        if self.retained_stages()?.len() >= MAX_FAILED_STAGES {
            return Err("Plugin storage retains 32 installation attempts. Review and remove unused staging data before building again.".into());
        }
        let name = format!("build-{}", uuid::Uuid::new_v4());
        self.staging.create_dir(&name).map_err(error)?;
        let directory = strict(&self.staging, &name, false)?;
        let path = self.root.join("staging").join(&name);
        Ok((name, path, directory))
    }

    pub(super) fn recovery_status(profile: &Path, name: &str) -> Result<serde_json::Value, String> {
        stage_name(name)?;
        let owner = Dir::open_ambient_dir(profile, cap_std::ambient_authority()).map_err(error)?;
        let root = strict(&owner, "plugin-bundles", false)?;
        let staging = strict(&root, "staging", false)?;
        let stage = strict(&staging, name, false)?;
        let file = if name.starts_with("build-") {
            match stage.symlink_metadata("result.json") {
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    return Ok(serde_json::json!({
                        "phase":"interrupted",
                        "error":"Inspect the source to review a fresh build. The interrupted build was not resumed."
                    }));
                }
                _ => "result.json",
            }
        } else {
            "status.json"
        };
        let bytes = read(&stage, file, 8192)?;
        serde_json::from_slice(&bytes).map_err(|_| "Plugin recovery receipt is incomplete.".into())
    }

    pub fn review_stage(&self, name: &str) -> Result<Recovery, String> {
        stage_name(name)?;
        Self::review_entry(&self.staging, name)
    }

    fn review_entry(parent: &Dir, name: &str) -> Result<Recovery, String> {
        let metadata = parent.symlink_metadata(name).map_err(error)?;
        if metadata.file_type().is_symlink()
            || parent.canonicalize(name).map_err(error)? != Path::new(name)
        {
            return Err("Plugin recovery path is redirected. Its files were preserved.".into());
        }
        let mut review = Recovery {
            stage: name.into(),
            regular_file: metadata.is_file(),
            files: vec![],
            directories: vec![],
        };
        if metadata.is_file() {
            let bytes = read(parent, name, MAX_ARCHIVE_BYTES)?;
            review.files.push(Resource {
                path: name.into(),
                bytes: bytes.len(),
                digest: format!("{:x}", Sha256::digest(&bytes)),
            });
        } else if metadata.is_dir() {
            let directory = strict(parent, name, false)?;
            let mut available = MAX_BUNDLE_BYTES + MAX_ARCHIVE_BYTES;
            recovery_files(&directory, "", &mut review, &mut available)?;
        } else {
            return Err("Plugin recovery contains a special file. Its data was preserved.".into());
        }
        review.files.sort_by(|a, b| a.path.cmp(&b.path));
        review.directories.sort();
        Ok(review)
    }

    pub fn remove_stage(&self, review: &Recovery) -> Result<(), String> {
        // Never recursively remove an ambient or computed path. Recheck the
        // reviewed inventory, then remove only those files through its handle.
        stage_name(&review.stage)?;
        Self::remove_entry(&self.staging, review)
    }

    fn remove_entry(parent: &Dir, review: &Recovery) -> Result<(), String> {
        if Self::review_entry(parent, &review.stage)? != *review {
            return Err("Recovery files changed after inspection. Inspect them again before removing retained data.".into());
        }
        if review.regular_file {
            return parent.remove_file(&review.stage).map_err(error);
        }
        let directory = strict(parent, &review.stage, false)?;
        for resource in &review.files {
            let bytes = recovery_read(&directory, &resource.path, MAX_ARCHIVE_BYTES)?;
            if bytes.len() != resource.bytes
                || format!("{:x}", Sha256::digest(&bytes)) != resource.digest
            {
                return Err(
                    "Recovery file changed during removal. Remaining data was preserved.".into(),
                );
            }
            directory.remove_file(&resource.path).map_err(error)?;
        }
        let mut directories = review.directories.clone();
        directories.sort_by_key(|p| std::cmp::Reverse(p.split('/').count()));
        for path in directories {
            directory.remove_dir(path).map_err(error)?;
        }
        drop(directory);
        parent.remove_dir(&review.stage).map_err(error)
    }

    /// The caller publishes its catalogue transaction only after this succeeds.
    /// A catalogue failure leaves unreferenced content, never a half-version.
    pub fn publish(&self, inspected: &Inspected) -> Result<PathBuf, String> {
        inspected.snapshot.validate()?;
        let verified = inspect(
            inspected.snapshot.manifest.ecosystem,
            inspected.tree.clone(),
        )?;
        if verified.snapshot != inspected.snapshot {
            return Err(
                "Reviewed plugin content or metadata changed. Inspect the source again.".into(),
            );
        }
        let digest = &inspected.snapshot.digest;
        if self.content.symlink_metadata(digest).is_ok() {
            self.verify(&inspected.snapshot)?;
            return self.payload_path(digest);
        }
        if names(&self.content, MAX_CACHED_VERSIONS)?.len() >= MAX_CACHED_VERSIONS {
            return Err("Plugin storage retains 512 versions. Remove an unused version before installing more.".into());
        }
        if self.retained_stages()?.len() >= MAX_FAILED_STAGES {
            return Err("Plugin storage retains 32 interrupted installations. Inspect and remove their unused staging data before retrying.".into());
        }
        let name = format!("stage-{}", uuid::Uuid::new_v4());
        self.staging.create_dir(&name).map_err(error)?;
        let stage = strict(&self.staging, &name, false)?;
        let payload = strict(&stage, "payload", true)?;
        write_tree(&payload, &inspected.tree, None)?;
        let receipt = serde_json::to_vec(&Receipt::from(&inspected.snapshot)).map_err(error)?;
        if receipt.len() > MAX_RECEIPT_BYTES {
            return Err(
                "Plugin resource receipt exceeds 2 MiB; the staged files remain for inspection."
                    .into(),
            );
        }
        write_new(&stage, "receipt.json", &receipt)?;
        self.check_directory(&stage, &inspected.snapshot)?;
        // Windows cannot rename the stage while its directory handles are open.
        drop(payload);
        drop(stage);
        // Never replace an earlier version. A concurrent publisher may have won.
        if self.content.symlink_metadata(digest).is_ok() {
            self.verify(&inspected.snapshot)?;
            return self.payload_path(digest);
        }
        self.staging
            .rename(&name, &self.content, digest)
            .map_err(error)?;
        self.verify(&inspected.snapshot)?;
        self.payload_path(digest)
    }

    pub fn retain_archive(&self, bytes: &[u8]) -> Result<String, String> {
        if bytes.is_empty() || bytes.len() > MAX_ARCHIVE_BYTES {
            return Err("Original plugin archive exceeds 32 MiB or is empty.".into());
        }
        let digest = format!("{:x}", Sha256::digest(bytes));
        if self.archives.symlink_metadata(&digest).is_ok() {
            if self.archive(&digest)? != bytes {
                return Err(
                    "Retained plugin archive changed. Existing bytes were preserved.".into(),
                );
            }
            return Ok(digest);
        }
        if names(&self.archives, MAX_CACHED_VERSIONS)?.len() >= MAX_CACHED_VERSIONS {
            return Err("Plugin storage retains 512 source archives. Remove an unused version before installing more.".into());
        }
        if self.retained_stages()?.len() >= MAX_FAILED_STAGES {
            return Err("Plugin storage retains 32 interrupted installations. Inspect retained staging data before retrying.".into());
        }
        let stage = format!("archive-{}", uuid::Uuid::new_v4());
        write_new(&self.staging, &stage, bytes)?;
        if self.archives.symlink_metadata(&digest).is_ok() {
            if self.archive(&digest)? != bytes {
                return Err(
                    "Retained plugin archive changed. Existing bytes were preserved.".into(),
                );
            }
        } else {
            self.staging
                .rename(&stage, &self.archives, &digest)
                .map_err(error)?;
        }
        Ok(digest)
    }

    pub fn archive(&self, digest: &str) -> Result<Vec<u8>, String> {
        if !valid_digest(digest) {
            return Err("Choose an exact retained plugin archive.".into());
        }
        let bytes = read(&self.archives, digest, MAX_ARCHIVE_BYTES)?;
        if format!("{:x}", Sha256::digest(&bytes)) != digest {
            return Err("Retained plugin archive changed. Existing bytes were preserved; reimport the original source.".into());
        }
        Ok(bytes)
    }

    fn check_directory(&self, directory: &Dir, snapshot: &Snapshot) -> Result<(), String> {
        if names(directory, 3)? != ["payload", "receipt.json"] {
            return Err("Plugin storage contains unknown files. Preserve or move those files before recovery.".into());
        }
        let receipt: Receipt =
            serde_json::from_slice(&read(directory, "receipt.json", MAX_RECEIPT_BYTES)?)
                .map_err(error)?;
        if receipt != Receipt::from(snapshot) {
            return Err("Plugin resource receipt changed. Reinstall the original package; retained files remain.".into());
        }
        let payload = strict(directory, "payload", false)?;
        let mut actual = Tree::default();
        Tree::walk(&payload, "", &mut actual, false)?;
        if actual.digest() != snapshot.digest
            || actual.resources() != snapshot.resources
            || actual.directories() != snapshot.directories
        {
            return Err("Installed plugin resources changed. Retained files were preserved; inspect or reinstall the original version.".into());
        }
        if inspect(snapshot.manifest.ecosystem, actual)?.snapshot != *snapshot {
            return Err("Plugin manifest metadata differs from its retained files. Inspect the original version again.".into());
        }
        Ok(())
    }

    pub fn verify(&self, snapshot: &Snapshot) -> Result<(), String> {
        snapshot.validate()?;
        let directory = strict(&self.content, &snapshot.digest, false)?;
        self.check_directory(&directory, snapshot)
    }

    pub fn resource(&self, snapshot: &Snapshot, path: &str) -> Result<Vec<u8>, String> {
        snapshot.validate()?;
        let resource = snapshot
            .resources
            .iter()
            .find(|r| r.path == path)
            .ok_or("Resource is not part of the pinned plugin version.")?;
        let directory = strict(&self.content, &snapshot.digest, false)?;
        let payload = strict(&directory, "payload", false)?;
        let bytes = read(&payload, path, resource.bytes)?;
        if bytes.len() != resource.bytes
            || format!("{:x}", Sha256::digest(&bytes)) != resource.digest
        {
            return Err("Pinned plugin resource changed. Keep progress and reinstall its original version before using it.".into());
        }
        Ok(bytes)
    }

    /// Call only after the store and active-run pins both report no references.
    /// Refuse unknown/changed files rather than recursively deleting a directory.
    pub fn remove_unreferenced(&self, snapshot: &Snapshot) -> Result<(), String> {
        self.verify(snapshot)?;
        let directory = strict(&self.content, &snapshot.digest, false)?;
        let payload = strict(&directory, "payload", false)?;
        for resource in &snapshot.resources {
            self.resource(snapshot, &resource.path)?;
            payload.remove_file(&resource.path).map_err(error)?;
        }
        let mut directories = snapshot.directories.clone();
        directories.sort_by_key(|path| std::cmp::Reverse(path.split('/').count()));
        for path in directories {
            payload.remove_dir(path).map_err(error)?;
        }
        drop(payload);
        directory.remove_dir("payload").map_err(error)?;
        directory.remove_file("receipt.json").map_err(error)?;
        drop(directory);
        self.content.remove_dir(&snapshot.digest).map_err(error)
    }
}

pub(super) fn write_tree(
    payload: &Dir,
    tree: &Tree,
    cancel: Option<&CancellationToken>,
) -> Result<(), String> {
    let check = || {
        if cancel.is_some_and(CancellationToken::is_cancelled) {
            return Err("Build canceled while preparing the plugin workspace.".to_owned());
        }
        Ok(())
    };
    for directory in tree.directories() {
        check()?;
        let mut parent = payload.try_clone().map_err(error)?;
        for part in directory.split('/') {
            parent = strict(&parent, part, true)?;
        }
    }
    for (path, bytes) in tree.files() {
        check()?;
        write_new(payload, path, bytes)?;
    }
    Ok(())
}

fn recovery_read(root: &Dir, path: &str, limit: usize) -> Result<Vec<u8>, String> {
    if let Some(path) = path.strip_prefix("payload/") {
        read(&strict(root, "payload", false)?, path, limit)
    } else {
        read(root, path, limit)
    }
}

fn recovery_files(
    root: &Dir,
    prefix: &str,
    review: &mut Recovery,
    available: &mut usize,
) -> Result<(), String> {
    let current = if prefix.is_empty() {
        root.try_clone()
    } else {
        root.open_dir(prefix)
    }
    .map_err(error)?;
    for entry in current.entries().map_err(error)? {
        if review.files.len() + review.directories.len() >= MAX_ENTRIES + 16 {
            return Err(
                "Recovery inventory exceeds its entry limit. Retained data was preserved.".into(),
            );
        }
        let name = entry
            .map_err(error)?
            .file_name()
            .into_string()
            .map_err(error)?;
        let path = if prefix.is_empty() {
            name
        } else {
            format!("{prefix}/{name}")
        };
        dolores_core::skill_packages::validate_path(
            path.strip_prefix("payload/").unwrap_or(&path),
        )?;
        let metadata = root.symlink_metadata(&path).map_err(error)?;
        if metadata.file_type().is_symlink()
            || root.canonicalize(&path).map_err(error)? != Path::new(&path)
        {
            return Err(
                "Recovery inventory contains a redirected path. Its files were preserved.".into(),
            );
        }
        if metadata.is_file() {
            if metadata.len() > *available as u64 {
                return Err(
                    "Recovery inventory exceeds 96 MiB. Retained data was preserved.".into(),
                );
            }
            let bytes = recovery_read(root, &path, MAX_ARCHIVE_BYTES.min(*available))?;
            *available -= bytes.len();
            review.files.push(Resource {
                path,
                bytes: bytes.len(),
                digest: format!("{:x}", Sha256::digest(&bytes)),
            });
        } else if metadata.is_dir() {
            review.directories.push(path.clone());
            recovery_files(root, &path, review, available)?;
        } else {
            return Err(
                "Recovery inventory contains a special file. Its data was preserved.".into(),
            );
        }
    }
    Ok(())
}

fn names(directory: &Dir, limit: usize) -> Result<Vec<String>, String> {
    let mut names = BTreeSet::new();
    for entry in directory.entries().map_err(error)? {
        if names.len() >= limit {
            return Err(
                "Plugin storage exceeds its entry allocation. Inspect retained installation data."
                    .into(),
            );
        }
        names.insert(
            entry
                .map_err(error)?
                .file_name()
                .into_string()
                .map_err(error)?,
        );
    }
    Ok(names.into_iter().collect())
}
