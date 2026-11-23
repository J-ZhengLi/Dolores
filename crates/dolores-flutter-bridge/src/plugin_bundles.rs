//! Inert ecosystem package inspection. Execution and installation are separate.
pub mod acquisition;
mod build;
pub mod cache;
pub(crate) mod host;
pub(super) mod manifests;
pub(crate) mod resources;
mod tree;

use dolores_core::plugin_bundles::{Ecosystem, Snapshot};
use sha2::{Digest, Sha256};
pub use tree::Tree;

#[derive(Clone, Debug)]
pub struct Inspected {
    pub snapshot: Snapshot,
    pub tree: Tree,
    /// Original archive digest, distinct from normalized bundle content identity.
    pub archive_digest: Option<String>,
}

pub fn inspect(ecosystem: Ecosystem, tree: Tree) -> Result<Inspected, String> {
    let snapshot = Snapshot {
        schema: 1,
        digest: tree.digest(),
        manifest: manifests::parse(ecosystem, &tree)?,
        resources: tree.resources(),
        directories: tree.directories(),
    };
    snapshot.validate()?;
    Ok(Inspected {
        snapshot,
        tree,
        archive_digest: None,
    })
}

pub fn inspect_archive(
    ecosystem: Ecosystem,
    bytes: &[u8],
    subdirectory: Option<&str>,
) -> Result<Inspected, String> {
    let tree = Tree::archive(bytes)?.select(ecosystem, subdirectory)?;
    let mut inspected = inspect(ecosystem, tree)?;
    inspected.archive_digest = Some(format!("{:x}", Sha256::digest(bytes)));
    Ok(inspected)
}

pub fn inspect_directory(
    ecosystem: Ecosystem,
    path: &std::path::Path,
) -> Result<Inspected, String> {
    inspect(ecosystem, Tree::directory(path)?)
}

#[cfg(test)]
mod tests;
