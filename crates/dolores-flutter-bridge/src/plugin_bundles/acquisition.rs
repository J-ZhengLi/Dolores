//! Explicit source acquisition. It writes only owned staging and never executes
//! package lifecycle scripts, Git hooks, a source checkout, or a model request.
use super::{inspect_archive, inspect_directory, Inspected};
use crate::skill_packages::bundles::{read, strict, write_new};
use cap_std::fs::{Dir, OpenOptions};
use dolores_core::plugin_bundles::{Ecosystem, Source, SourceKind, MAX_ARCHIVE_BYTES};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    io::{Read, Write},
    path::{Path, PathBuf},
    time::Duration,
};
use tokio_util::sync::CancellationToken;
use url::Url;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
pub enum Request {
    Directory {
        path: PathBuf,
    },
    Archive {
        path: PathBuf,
        digest: Option<String>,
        subdirectory: Option<String>,
    },
    Repository {
        repository: String,
        revision: String,
        digest: String,
        subdirectory: Option<String>,
    },
    Package {
        name: String,
        version: String,
        url: String,
        digest: String,
    },
}

#[derive(Debug)]
pub struct Acquired {
    pub inspected: Inspected,
    pub source: Source,
    pub archive: Option<Vec<u8>>,
    pub stage: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Progress {
    pub phase: &'static str,
    pub bytes: usize,
    pub stage: Option<String>,
}

fn cancelled(cancel: &CancellationToken) -> Result<(), String> {
    if cancel.is_cancelled() {
        Err("Plugin inspection canceled. Previous installations remain; partial downloads stay in recovery details.".into())
    } else {
        Ok(())
    }
}
fn verify(bytes: &[u8], expected: &str) -> Result<(), String> {
    if !dolores_core::skill_packages::valid_digest(expected) {
        return Err(
            "Enter the expected SHA-256 digest as 64 lowercase hexadecimal characters.".into(),
        );
    }
    if format!("{:x}", Sha256::digest(bytes)) != expected {
        return Err("Plugin archive digest does not match the chosen source. Check its published digest; the downloaded bytes remain in recovery details.".into());
    }
    Ok(())
}
fn public_url(value: &str, allow_loopback: bool) -> Result<Url, String> {
    let url = Url::parse(value).map_err(|_| "Enter a valid HTTPS package URL.")?;
    if value.len() > 4096
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
        || !(url.scheme() == "https"
            || (allow_loopback && url.scheme() == "http" && url.host_str() == Some("127.0.0.1")))
    {
        return Err(
            "Package URLs need HTTPS without embedded credentials, query parameters or fragments."
                .into(),
        );
    }
    Ok(url)
}

fn repository_url(repository: &str, revision: &str) -> Result<String, String> {
    let url = public_url(repository, false)?;
    if url.host_str() != Some("github.com") || url.port().is_some() {
        return Err("Repository acquisition currently supports public GitHub repositories. Use a pinned distribution archive for another host.".into());
    }
    let segments: Vec<_> = url
        .path()
        .trim_end_matches('/')
        .split('/')
        .filter(|p| !p.is_empty())
        .collect();
    if segments.len() != 2
        || segments.iter().any(|p| {
            !p.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
        })
        || segments.iter().any(|p| matches!(*p, "." | ".."))
        || revision.len() != 40
        || !revision
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return Err("Choose an owner/repository URL and an exact 40-character Git commit, then supply its archive digest.".into());
    }
    Ok(format!(
        "https://codeload.github.com/{}/{}/zip/{revision}",
        segments[0],
        segments[1].strip_suffix(".git").unwrap_or(segments[1])
    ))
}

struct Stage {
    directory: Dir,
    name: String,
}
impl Stage {
    fn new(profile: &Path, request: &Request) -> Result<Self, String> {
        let profile =
            std::fs::canonicalize(profile).map_err(|_| "Plugin profile storage is unavailable.")?;
        let owner = Dir::open_ambient_dir(profile, cap_std::ambient_authority())
            .map_err(|_| "Plugin profile cannot be opened.")?;
        let root = strict(&owner, "plugin-bundles", true)?;
        let stages = strict(&root, "staging", true)?;
        if stages
            .entries()
            .map_err(|_| "Plugin recovery data cannot be listed.")?
            .take(32)
            .count()
            >= 32
        {
            return Err("There are 32 retained installation attempts. Inspect and remove unused recovery data before retrying.".into());
        }
        let name = format!("download-{}", uuid::Uuid::new_v4());
        stages
            .create_dir(&name)
            .map_err(|_| "Could not create plugin download staging.")?;
        let directory = strict(&stages, &name, false)?;
        write_new(
            &directory,
            "request.json",
            &serde_json::to_vec(request).map_err(|_| "Plugin source could not be recorded.")?,
        )?;
        Ok(Self { directory, name })
    }
    fn state(&self, phase: &str, bytes: usize, problem: Option<&str>) -> Result<(), String> {
        let value = serde_json::json!({"schema":1,"phase":phase,"bytes":bytes,"error":problem});
        // Only this operation owns the newly created stage handle. Keep a
        // complete final receipt even when a network read ended with an error.
        let mut options = OpenOptions::new();
        options.write(true).create(true).truncate(true);
        let mut file = self
            .directory
            .open_with("status.json", &options)
            .map_err(|_| "Could not save plugin acquisition status.")?;
        file.write_all(
            &serde_json::to_vec(&value)
                .map_err(|_| "Could not encode plugin acquisition status.")?,
        )
        .and_then(|()| file.sync_all())
        .map_err(|_| "Could not save plugin acquisition status.".to_owned())
    }
}

pub async fn acquire(
    profile: &Path,
    ecosystem: Ecosystem,
    request: Request,
    cancel: CancellationToken,
    progress: impl Fn(Progress) + Send + Sync,
) -> Result<Acquired, String> {
    acquire_with(profile, ecosystem, request, cancel, progress, false).await
}

async fn acquire_with(
    profile: &Path,
    ecosystem: Ecosystem,
    request: Request,
    cancel: CancellationToken,
    progress: impl Fn(Progress) + Send + Sync,
    allow_loopback: bool,
) -> Result<Acquired, String> {
    cancelled(&cancel)?;
    if let Request::Directory { path } = &request {
        progress(Progress {
            phase: "inspecting",
            bytes: 0,
            stage: None,
        });
        let path = path.clone();
        let location = path.to_string_lossy().into_owned();
        let inspected = tokio::task::spawn_blocking(move || inspect_directory(ecosystem, &path))
            .await
            .map_err(|_| "Plugin directory inspection stopped unexpectedly.")??;
        cancelled(&cancel)?;
        let source = Source {
            kind: SourceKind::Directory,
            location,
            revision: None,
            subdirectory: None,
            archive_digest: None,
        };
        source.validate()?;
        return Ok(Acquired {
            inspected,
            source,
            archive: None,
            stage: None,
        });
    }
    let (mut source, expected, remote) = match &request {
        Request::Archive {
            path,
            digest,
            subdirectory,
        } => {
            if !path.is_absolute() {
                return Err("Choose an absolute plugin archive path.".into());
            }
            (
                Source {
                    kind: SourceKind::Archive,
                    location: path.to_string_lossy().into(),
                    revision: None,
                    subdirectory: subdirectory.clone(),
                    archive_digest: None,
                },
                digest.clone(),
                None,
            )
        }
        Request::Repository {
            repository,
            revision,
            digest,
            subdirectory,
        } => {
            let url = repository_url(repository, revision)?;
            (
                Source {
                    kind: SourceKind::Repository,
                    location: repository.clone(),
                    revision: Some(revision.clone()),
                    subdirectory: subdirectory.clone(),
                    archive_digest: Some(digest.clone()),
                },
                Some(digest.clone()),
                Some(url),
            )
        }
        Request::Package {
            name,
            version,
            url,
            digest,
        } => {
            if !dolores_core::plugin_bundles::valid_namespace(name) {
                return Err(
                    "Enter the exact package name, including its scope when present.".into(),
                );
            }
            public_url(url, allow_loopback)?;
            let source = Source {
                kind: SourceKind::Package,
                location: url.clone(),
                revision: Some(version.clone()),
                subdirectory: None,
                archive_digest: Some(digest.clone()),
            };
            if !allow_loopback {
                source.validate()?;
            }
            (source, Some(digest.clone()), Some(url.clone()))
        }
        Request::Directory { .. } => unreachable!(),
    };
    if let Some(digest) = &expected {
        if !dolores_core::skill_packages::valid_digest(digest) {
            return Err(
                "Enter the expected SHA-256 digest as 64 lowercase hexadecimal characters.".into(),
            );
        }
    }
    if let Some(path) = &source.subdirectory {
        dolores_core::skill_packages::validate_path(path)?;
    }
    if remote.is_some() && !allow_loopback {
        source.validate()?;
    }
    let stage = Stage::new(profile, &request)?;
    let report = |phase, bytes| {
        progress(Progress {
            phase,
            bytes,
            stage: Some(stage.name.clone()),
        })
    };
    let result: Result<Vec<u8>, String> = async {
        stage.state("acquiring",0,None)?;
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        let mut retained = stage.directory.open_with("source.part", &options).map_err(|_| "Could not create staged plugin download.")?;
        let mut bytes = Vec::new();
        if let Some(url) = remote {
            report("downloading",0);
            let client = reqwest::Client::builder().connect_timeout(Duration::from_secs(10)).timeout(Duration::from_secs(120))
                .redirect(reqwest::redirect::Policy::none()).build().map_err(|_| "Plugin download client is unavailable.")?;
            let mut response = tokio::select! {
                _ = cancel.cancelled() => return Err("Plugin download canceled. Partial bytes remain in recovery details.".into()),
                response = client.get(url).send() => response.map_err(|_| "Plugin download is unavailable. Check the connection and retry the pinned source.")?,
            };
            if !response.status().is_success() {
                return Err(format!("Plugin download returned HTTP {}. Use a direct distribution URL; redirects and authentication are not followed.", response.status().as_u16()));
            }
            if response.content_length().is_some_and(|length| length > MAX_ARCHIVE_BYTES as u64) { return Err("Plugin download exceeds 32 MiB. Choose a smaller distribution.".into()); }
            loop {
                let chunk = tokio::select! {
                    _ = cancel.cancelled() => return Err("Plugin download canceled. Partial bytes remain in recovery details.".into()),
                    chunk = response.chunk() => chunk.map_err(|_| "Plugin download was interrupted. Partial bytes remain; retry the pinned source." )?,
                };
                let Some(chunk) = chunk else { break };
                if bytes.len().saturating_add(chunk.len()) > MAX_ARCHIVE_BYTES { return Err("Plugin download exceeds 32 MiB. Partial bytes remain in recovery details.".into()); }
                retained.write_all(&chunk).map_err(|_| "Plugin staging storage is full or unavailable. Previous installations remain.")?;
                bytes.extend_from_slice(&chunk);
                report("downloading",bytes.len());
            }
        } else if let Request::Archive { path, .. } = &request {
            report("reading",0);
            let metadata = std::fs::symlink_metadata(path).map_err(|_| "Plugin archive is unavailable. Choose it again.")?;
            if !metadata.is_file() || metadata.file_type().is_symlink() || metadata.len() > MAX_ARCHIVE_BYTES as u64 { return Err("Choose an ordinary plugin archive within 32 MiB.".into()); }
            std::fs::File::open(path).map_err(|_| "Plugin archive cannot be opened.")?.take((MAX_ARCHIVE_BYTES+1) as u64).read_to_end(&mut bytes).map_err(|_| "Plugin archive could not be read. Choose it again.")?;
            if bytes.is_empty() || bytes.len() > MAX_ARCHIVE_BYTES { return Err("Choose a nonempty plugin archive within 32 MiB.".into()); }
            retained.write_all(&bytes).map_err(|_| "Plugin staging storage is full or unavailable.")?;
        }
        retained.sync_all().map_err(|_| "Plugin staged bytes could not be saved.")?;
        cancelled(&cancel)?;
        report("verifying",bytes.len());
        if let Some(expected) = &expected { verify(&bytes, expected)?; }
        Ok(bytes)
    }.await;
    let bytes = match result {
        Ok(bytes) => bytes,
        Err(error) => {
            let length = stage
                .directory
                .metadata("source.part")
                .map_or(0, |m| m.len() as usize);
            let _ = stage.state(
                if cancel.is_cancelled() {
                    "canceled"
                } else {
                    "failed"
                },
                length,
                Some(&error),
            );
            return Err(format!("{error} Recovery attempt: {}.", stage.name));
        }
    };
    source.archive_digest = Some(format!("{:x}", Sha256::digest(&bytes)));
    report("inspecting", bytes.len());
    let input = bytes.clone();
    let subdirectory = source.subdirectory.clone();
    let inspected = tokio::task::spawn_blocking(move || {
        inspect_archive(ecosystem, &input, subdirectory.as_deref())
    })
    .await
    .map_err(|_| "Plugin archive inspection stopped unexpectedly.")?;
    let inspected = match inspected {
        Ok(inspected) => inspected,
        Err(error) => {
            let _ = stage.state("failed", bytes.len(), Some(&error));
            return Err(format!("{error} Recovery attempt: {}.", stage.name));
        }
    };
    if let Request::Package { name, version, .. } = &request {
        if inspected.snapshot.manifest.name != *name
            || inspected.snapshot.manifest.version != *version
        {
            let error = "Downloaded package name or version does not match the chosen pin. Check the source before retrying.";
            stage.state("failed", bytes.len(), Some(error))?;
            return Err(error.into());
        }
    }
    cancelled(&cancel)?;
    if !allow_loopback {
        source.validate()?;
    }
    stage.state("ready", bytes.len(), None)?;
    report("ready", bytes.len());
    Ok(Acquired {
        inspected,
        source,
        archive: Some(bytes),
        stage: Some(stage.name),
    })
}

/// Read a bounded status receipt without treating partial bytes as a package.
pub fn recovery_status(profile: &Path, name: &str) -> Result<serde_json::Value, String> {
    if !name.starts_with("download-") || uuid::Uuid::parse_str(&name[9..]).is_err() {
        return Err("Choose an exact download recovery attempt.".into());
    }
    let profile = Dir::open_ambient_dir(profile, cap_std::ambient_authority())
        .map_err(|_| "Plugin profile is unavailable.")?;
    let root = strict(&profile, "plugin-bundles", false)?;
    let stages = strict(&root, "staging", false)?;
    let stage = strict(&stages, name, false)?;
    let status = read(&stage, "status.json", 8192)?;
    serde_json::from_slice(&status).map_err(|_| {
        "Plugin recovery receipt is incomplete. Retained bytes remain available.".into()
    })
}

#[cfg(test)]
mod tests;
