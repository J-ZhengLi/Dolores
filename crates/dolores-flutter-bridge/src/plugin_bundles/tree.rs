use cap_std::fs::Dir;
use dolores_core::{
    plugin_bundles::*,
    skill_packages::{validate_path, Resource},
};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    io::{Cursor, Read},
    path::Path,
};

#[derive(Clone, Debug, Default)]
pub struct Tree {
    files: BTreeMap<String, Vec<u8>>,
    directories: BTreeMap<String, String>,
    explicit: BTreeSet<String>,
    bytes: usize,
}

impl Tree {
    pub fn files(&self) -> &BTreeMap<String, Vec<u8>> {
        &self.files
    }
    pub fn directories(&self) -> Vec<String> {
        self.directories
            .values()
            .cloned()
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect()
    }
    pub fn get(&self, path: &str) -> Option<&[u8]> {
        self.files.get(path).map(Vec::as_slice)
    }
    pub fn has_directory(&self, path: &str) -> bool {
        self.directories
            .get(&path.to_lowercase())
            .is_some_and(|p| p == path)
    }
    pub fn resources(&self) -> Vec<Resource> {
        self.files
            .iter()
            .map(|(path, bytes)| Resource {
                path: path.clone(),
                bytes: bytes.len(),
                digest: format!("{:x}", Sha256::digest(bytes)),
            })
            .collect()
    }
    pub fn digest(&self) -> String {
        let mut digest = Sha256::new();
        digest.update(b"dolores-plugin-bundle-v1\0");
        for path in self.directories() {
            digest.update(b"D");
            digest.update((path.len() as u64).to_le_bytes());
            digest.update(path.as_bytes());
        }
        for (path, bytes) in &self.files {
            digest.update(b"F");
            digest.update((path.len() as u64).to_le_bytes());
            digest.update(path.as_bytes());
            digest.update((bytes.len() as u64).to_le_bytes());
            digest.update(bytes);
        }
        format!("{:x}", digest.finalize())
    }
    pub fn insert(&mut self, path: &str, bytes: Option<Vec<u8>>) -> Result<(), String> {
        validate_path(path)?;
        let key = path.to_lowercase();
        if self.explicit.contains(&key) {
            return Err(format!(
                "Plugin contains duplicate or case-colliding path {path}."
            ));
        }
        let is_file = bytes.is_some();
        if is_file && self.directories.contains_key(&key) {
            return Err(format!("Plugin file collides with a directory: {path}."));
        }
        let mut parents = Vec::new();
        let mut parent = if is_file {
            path.rsplit_once('/').map(|(p, _)| p)
        } else {
            Some(path)
        };
        while let Some(path) = parent {
            let lower = path.to_lowercase();
            if self.files.keys().any(|p| p.to_lowercase() == lower)
                || self.directories.get(&lower).is_some_and(|p| p != path)
            {
                return Err(format!(
                    "Plugin parent collides or differs in case: {path}."
                ));
            }
            parents.push((lower, path.to_owned()));
            parent = path.rsplit_once('/').map(|(p, _)| p);
        }
        let size = bytes.as_ref().map_or(0, Vec::len);
        let count = self.files.len()
            + usize::from(is_file)
            + self.directories.len()
            + parents
                .iter()
                .filter(|(key, _)| !self.directories.contains_key(key))
                .count();
        if size > MAX_FILE_BYTES
            || self.bytes.saturating_add(size) > MAX_BUNDLE_BYTES
            || count > MAX_ENTRIES
        {
            return Err("Plugin exceeds 16 MiB per file, 64 MiB expanded, or 4096 files and directories. Choose a smaller distribution.".into());
        }
        self.explicit.insert(key);
        self.directories.extend(parents);
        self.bytes += size;
        if let Some(bytes) = bytes {
            self.files.insert(path.to_owned(), bytes);
        }
        Ok(())
    }

    pub fn archive(bytes: &[u8]) -> Result<Self, String> {
        if bytes.is_empty() || bytes.len() > MAX_ARCHIVE_BYTES {
            return Err("Choose a nonempty plugin ZIP or tar.gz within 32 MiB.".into());
        }
        if bytes.starts_with(b"PK") {
            Self::zip(bytes)
        } else if bytes.starts_with(&[0x1f, 0x8b]) {
            Self::tar(bytes)
        } else {
            Err("Choose a ZIP or gzip-compressed tar plugin distribution.".into())
        }
    }

    fn zip(bytes: &[u8]) -> Result<Self, String> {
        let mut archive = zip::ZipArchive::new(Cursor::new(bytes))
            .map_err(|_| "Plugin ZIP is invalid or interrupted. Download it again.")?;
        if archive.len() > MAX_ENTRIES {
            return Err("Plugin ZIP exceeds 4096 entries.".into());
        }
        let mut tree = Self::default();
        for index in 0..archive.len() {
            let mut entry = archive
                .by_index(index)
                .map_err(|_| "Plugin ZIP is encrypted or damaged.")?;
            let path = std::str::from_utf8(entry.name_raw())
                .map_err(|_| "Plugin filenames must use UTF-8.")?
                .to_owned();
            let directory = path.ends_with('/');
            if entry.unix_mode().is_some_and(|mode| {
                let kind = mode & 0o170000;
                kind != 0 && kind != if directory { 0o040000 } else { 0o100000 }
            }) {
                return Err("Plugin archive links and special files are unsupported.".into());
            }
            let content = if directory {
                if entry.size() != 0 {
                    return Err("Plugin ZIP directory contains file data.".into());
                }
                None
            } else {
                let size = entry.size();
                Some(tree.read_content(&mut entry, size)?)
            };
            tree.insert(
                if directory {
                    &path[..path.len() - 1]
                } else {
                    &path
                },
                content,
            )?;
        }
        Ok(tree)
    }

    fn tar(bytes: &[u8]) -> Result<Self, String> {
        let gzip = flate2::read::GzDecoder::new(Cursor::new(bytes));
        // Also bound headers, padding and extension entries, not only file bodies.
        let expanded_limit = MAX_BUNDLE_BYTES + MAX_ENTRIES * 2048;
        let mut archive = tar::Archive::new(gzip.take((expanded_limit + 1) as u64));
        let mut tree = Self::default();
        for (index, entry) in archive
            .entries()
            .map_err(|_| "Plugin tar.gz is invalid.")?
            .enumerate()
        {
            if index >= MAX_ENTRIES {
                return Err("Plugin tar.gz exceeds 4096 entries.".into());
            }
            let mut entry = entry.map_err(|_| "Plugin tar.gz is damaged or incomplete.")?;
            let kind = entry.header().entry_type();
            if !kind.is_file() && !kind.is_dir() {
                return Err("Plugin archive links and special files are unsupported.".into());
            }
            let path = std::str::from_utf8(&entry.path_bytes())
                .map_err(|_| "Plugin filenames must use UTF-8.")?
                .to_owned();
            let path = path.strip_suffix('/').unwrap_or(&path);
            let content = if kind.is_dir() {
                if entry.size() != 0 {
                    return Err("Plugin tar.gz directory contains file data.".into());
                }
                None
            } else {
                let size = entry.size();
                Some(tree.read_content(&mut entry, size)?)
            };
            tree.insert(path, content)?;
        }
        // Drain to validate gzip trailer/CRC and reject bombs in trailing padding.
        let mut remaining = archive.into_inner();
        std::io::copy(&mut remaining, &mut std::io::sink())
            .map_err(|_| "Plugin gzip checksum failed or download was interrupted.")?;
        if remaining.limit() == 0 {
            return Err("Plugin tar.gz expansion exceeds its bounded allocation.".into());
        }
        Ok(tree)
    }

    fn read_content(&self, read: &mut impl Read, size: u64) -> Result<Vec<u8>, String> {
        if size > MAX_FILE_BYTES as u64 || size > (MAX_BUNDLE_BYTES - self.bytes) as u64 {
            return Err("Plugin resource exceeds its file or expanded-size allowance.".into());
        }
        let mut bytes = Vec::new();
        read.take(size + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| "Plugin file is unreadable or the archive is interrupted.")?;
        if bytes.len() as u64 != size {
            return Err("Plugin file size does not match its saved metadata.".into());
        }
        Ok(bytes)
    }

    pub fn select(&self, ecosystem: Ecosystem, subdirectory: Option<&str>) -> Result<Self, String> {
        let has_manifest = |prefix: &str| {
            let path = |name: &str| {
                if prefix.is_empty() {
                    name.to_owned()
                } else {
                    format!("{prefix}/{name}")
                }
            };
            match ecosystem {
                Ecosystem::Codex => {
                    self.files.contains_key(&path("plugin.json"))
                        || self.files.contains_key(&path(".codex-plugin/plugin.json"))
                }
                Ecosystem::Dsh => self.files.contains_key(&path("package.json")),
            }
        };
        let mut selected = if let Some(path) = subdirectory {
            validate_path(path)?;
            path.to_owned()
        } else if has_manifest("") {
            return Ok(self.clone());
        } else {
            let first = self
                .files
                .keys()
                .next()
                .and_then(|p| p.split_once('/'))
                .map(|(p, _)| p)
                .ok_or(
                    "No plugin manifest found. Choose the package directory inside this archive.",
                )?;
            if !self
                .files
                .keys()
                .chain(self.directories.values())
                .all(|p| p == first || p.starts_with(&format!("{first}/")))
                || !has_manifest(first)
            {
                return Err("Archive contains no single plugin root. Choose its package subdirectory explicitly.".into());
            }
            first.to_owned()
        };
        // GitHub source archives add one repository/revision wrapper. An
        // explicit package subdirectory is repository-relative, while a fully
        // qualified archive path still works for ordinary multi-package ZIPs.
        if !has_manifest(&selected) && subdirectory.is_some() {
            if let Some(first) = self
                .files
                .keys()
                .next()
                .and_then(|p| p.split_once('/'))
                .map(|(p, _)| p)
            {
                let wrapped = format!("{first}/{selected}");
                if self
                    .files
                    .keys()
                    .chain(self.directories.values())
                    .all(|p| p == first || p.starts_with(&format!("{first}/")))
                    && has_manifest(&wrapped)
                {
                    selected = wrapped;
                }
            }
        }
        if !has_manifest(&selected) {
            return Err(
                "The selected package subdirectory has no manifest for this ecosystem.".into(),
            );
        }
        let prefix = format!("{selected}/");
        let mut tree = Self::default();
        for directory in self.directories() {
            if let Some(path) = directory.strip_prefix(&prefix) {
                tree.insert(path, None)?;
            }
        }
        for (path, bytes) in &self.files {
            if let Some(path) = path.strip_prefix(&prefix) {
                tree.insert(path, Some(bytes.clone()))?;
            }
        }
        Ok(tree)
    }

    pub fn directory(path: &Path) -> Result<Self, String> {
        if !path.is_absolute() {
            return Err("Choose an absolute plugin directory.".into());
        }
        let root = std::fs::canonicalize(path).map_err(|_| "Plugin directory is unavailable.")?;
        let directory = Dir::open_ambient_dir(root, cap_std::ambient_authority())
            .map_err(|_| "Plugin directory cannot be opened.")?;
        let mut tree = Self::default();
        Self::walk(&directory, "", &mut tree, true)?;
        Ok(tree)
    }

    pub(super) fn walk(
        root: &Dir,
        prefix: &str,
        tree: &mut Self,
        skip_git: bool,
    ) -> Result<(), String> {
        let directory = if prefix.is_empty() {
            root.try_clone()
        } else {
            root.open_dir(prefix)
        }
        .map_err(|_| "Plugin directory changed during inspection.")?;
        for entry in directory
            .entries()
            .map_err(|_| "Plugin directory cannot be listed.")?
        {
            let entry = entry.map_err(|_| "Plugin directory entry is unavailable.")?;
            let name = entry
                .file_name()
                .into_string()
                .map_err(|_| "Plugin filenames must use UTF-8.")?;
            // Git's administration is not part of a package tree. Never copy its
            // local credentials/remotes, hooks or unrelated object database.
            if skip_git && prefix.is_empty() && name.eq_ignore_ascii_case(".git") {
                continue;
            }
            let path = if prefix.is_empty() {
                name
            } else {
                format!("{prefix}/{name}")
            };
            validate_path(&path)?;
            let metadata = root
                .symlink_metadata(&path)
                .map_err(|_| "Plugin resource is unavailable.")?;
            if metadata.file_type().is_symlink()
                || root
                    .canonicalize(&path)
                    .map_err(|_| "Plugin resource cannot be resolved.")?
                    != Path::new(&path)
            {
                return Err("Plugin directory contains a link or redirected path. Choose an ordinary source distribution.".into());
            }
            if metadata.is_dir() {
                tree.insert(&path, None)?;
                Self::walk(root, &path, tree, skip_git)?;
            } else if metadata.is_file() {
                let mut file = root
                    .open(&path)
                    .map_err(|_| "Plugin file is unavailable.")?;
                if !file
                    .metadata()
                    .map_err(|_| "Plugin file metadata is unavailable.")?
                    .is_file()
                {
                    return Err("Plugin resource changed type during inspection.".into());
                }
                let bytes = tree.read_content(&mut file, metadata.len())?;
                if root
                    .canonicalize(&path)
                    .map_err(|_| "Plugin resource changed during inspection.")?
                    != Path::new(&path)
                {
                    return Err(
                        "Plugin resource changed during inspection. Inspect it again.".into(),
                    );
                }
                tree.insert(&path, Some(bytes))?;
            } else {
                return Err("Plugin directory contains a special file. Choose an ordinary source distribution.".into());
            }
        }
        Ok(())
    }
}
