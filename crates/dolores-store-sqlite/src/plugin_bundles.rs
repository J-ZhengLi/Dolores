use super::*;
use dolores_core::plugin_bundles::{
    Binding, Ecosystem, Installation, MAX_INSTALLATIONS, MAX_RECORD_BYTES,
};
use rusqlite::TransactionBehavior;

pub(super) fn migrate(connection: &Connection) -> Result<(), String> {
    connection
        .execute_batch(
            "BEGIN IMMEDIATE;
        CREATE TABLE IF NOT EXISTS plugin_installations (
            id TEXT PRIMARY KEY, root TEXT NOT NULL, namespace TEXT NOT NULL,
            revision INTEGER NOT NULL CHECK(revision>0),
            data TEXT NOT NULL CHECK(length(CAST(data AS BLOB))<=33554432),
            UNIQUE(root,namespace));
        CREATE TABLE IF NOT EXISTS plugin_pin_groups (owner TEXT PRIMARY KEY, roots TEXT NOT NULL);
        CREATE TABLE IF NOT EXISTS plugin_bundle_pins (
            owner TEXT NOT NULL REFERENCES plugin_pin_groups(owner) ON DELETE CASCADE,
            installation TEXT NOT NULL, digest TEXT NOT NULL, archive_digest TEXT,
            data TEXT NOT NULL CHECK(length(CAST(data AS BLOB))<=33554432),
            PRIMARY KEY(owner,installation));
        CREATE INDEX IF NOT EXISTS plugin_bundle_pin_digest ON plugin_bundle_pins(digest);
        CREATE INDEX IF NOT EXISTS plugin_bundle_pin_archive ON plugin_bundle_pins(archive_digest);
        PRAGMA user_version=54; COMMIT;",
        )
        .map_err(storage_error)
}

fn owner_valid(owner: &str) -> Result<(), String> {
    if owner.is_empty() || owner.len() > 256 || owner.chars().any(char::is_control) {
        return Err("Plugin resources need a valid native run owner.".into());
    }
    Ok(())
}

pub(super) fn record(connection: &Connection, id: &str) -> Result<Option<Installation>, String> {
    let row: Option<(String, String, u32, String)> = connection
        .query_row(
            "SELECT root,namespace,revision,data FROM plugin_installations WHERE id=?1",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .optional()
        .map_err(storage_error)?;
    row.map(|(root, namespace, revision, raw)| {
        if raw.len() > MAX_RECORD_BYTES { return Err("Plugin installation metadata exceeds its allocation.".into()); }
        let value: Installation = serde_json::from_str(&raw).map_err(storage_error)?;
        value.validate()?;
        if value.id != id || value.root != root || value.namespace != namespace || value.revision != revision {
            return Err("Plugin installation identity disagrees with its saved record. Retained files remain.".into());
        }
        Ok(value)
    }).transpose()
}

fn list(connection: &Connection, root: &str) -> Result<Vec<Installation>, String> {
    skill_packages::root_valid(root)?;
    let mut statement = connection
        .prepare("SELECT id FROM plugin_installations WHERE root=?1 ORDER BY namespace LIMIT 33")
        .map_err(storage_error)?;
    let ids = statement
        .query_map([root], |row| row.get::<_, String>(0))
        .map_err(storage_error)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(storage_error)?;
    if ids.len() > MAX_INSTALLATIONS {
        return Err(
            "Plugin catalogue exceeds 32 installations per scope. Retained files remain.".into(),
        );
    }
    ids.iter()
        .map(|id| {
            record(connection, id)?
                .ok_or_else(|| "Plugin catalogue changed. Refresh Plugins.".into())
        })
        .collect()
}

impl SqliteStore {
    pub(super) fn read_plugin_installation(
        &self,
        id: &str,
    ) -> Result<Option<Installation>, String> {
        record(&*self.lock()?, id)
    }

    pub(super) fn read_plugin_installations(
        &self,
        root: &str,
    ) -> Result<Vec<Installation>, String> {
        list(&*self.lock()?, root)
    }

    pub(super) fn put_plugin_installation(
        &self,
        value: &Installation,
        expected: Option<u32>,
    ) -> Result<(), String> {
        value.validate()?;
        if value.revision
            != expected
                .unwrap_or(0)
                .checked_add(1)
                .ok_or("Plugin revision overflow.")?
        {
            return Err(
                "Plugin revision does not match this edit. Refresh Plugins and inspect again."
                    .into(),
            );
        }
        let raw = serde_json::to_string(value).map_err(storage_error)?;
        if raw.len() > MAX_RECORD_BYTES {
            return Err(
                "Plugin installation metadata exceeds 32 MiB. Remove an unused retained version."
                    .into(),
            );
        }
        let mut connection = self.lock()?;
        let tx = connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(storage_error)?;
        let old = record(&tx, &value.id)?;
        if old.as_ref().map(|old| old.revision) != expected {
            return Err("Plugin changed after inspection. Refresh Plugins; the current version and your input remain.".into());
        }
        if let Some(old) = old {
            if old.root != value.root
                || old.namespace != value.namespace
                || old.ecosystem != value.ecosystem
            {
                return Err("An installed plugin cannot change its scope, namespace or ecosystem. Install a separate bundle.".into());
            }
            for retained in &value.versions {
                if let Some(previous) = old
                    .versions
                    .iter()
                    .find(|v| v.snapshot.digest == retained.snapshot.digest)
                {
                    if previous != retained {
                        return Err("A retained plugin version cannot be rewritten. Its original source and resources remain.".into());
                    }
                }
            }
        } else {
            let collision: bool = tx.query_row("SELECT EXISTS(SELECT 1 FROM plugin_installations WHERE root=?1 AND namespace=?2)", params![value.root, value.namespace], |r| r.get(0)).map_err(storage_error)?;
            if collision {
                return Err("Another installed plugin owns this namespace. Open that plugin to review an update or choose a different package.".into());
            }
            if list(&tx, &value.root)?.len() >= MAX_INSTALLATIONS {
                return Err("This scope has 32 installed plugins. Remove an unused plugin before adding another.".into());
            }
        }
        tx.execute("INSERT INTO plugin_installations(id,root,namespace,revision,data) VALUES(?1,?2,?3,?4,?5)
            ON CONFLICT(id) DO UPDATE SET revision=excluded.revision,data=excluded.data",
            params![value.id, value.root, value.namespace, value.revision, raw]).map_err(storage_error)?;
        if let Some(revision) = expected.filter(|_| value.ecosystem == Ecosystem::Dsh) {
            crate::conversation::revoke_plugin_inputs(&tx, &value.id, revision)?;
        }
        tx.commit().map_err(storage_error)
    }

    pub(super) fn forget_plugin_installation(&self, id: &str, expected: u32) -> Result<(), String> {
        let mut connection = self.lock()?;
        let tx = connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(storage_error)?;
        let old = record(&tx, id)?.ok_or("Plugin was already removed. Refresh Plugins.")?;
        if old.revision != expected {
            return Err(
                "Plugin changed after inspection. Refresh Plugins before removing it.".into(),
            );
        }
        tx.execute(
            "DELETE FROM plugin_installations WHERE id=?1 AND revision=?2",
            params![id, expected],
        )
        .map_err(storage_error)?;
        if old.ecosystem == Ecosystem::Dsh {
            crate::conversation::revoke_plugin_inputs(&tx, id, expected)?;
        }
        // Run-owned pins deliberately survive deleting the installation.
        tx.commit().map_err(storage_error)
    }

    pub(super) fn claim_plugin_bundles(
        &self,
        owner: &str,
        roots: &[String],
    ) -> Result<Vec<Binding>, String> {
        owner_valid(owner)?;
        if roots.is_empty() || roots.len() > 2 {
            return Err("Plugin selection needs Global and at most one working folder.".into());
        }
        let mut roots = roots.to_vec();
        roots.sort();
        roots.dedup();
        for root in &roots {
            skill_packages::root_valid(root)?;
        }
        let raw_roots = serde_json::to_string(&roots).map_err(storage_error)?;
        let mut connection = self.lock()?;
        let tx = connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(storage_error)?;
        let saved: Option<String> = tx
            .query_row(
                "SELECT roots FROM plugin_pin_groups WHERE owner=?1",
                [owner],
                |r| r.get(0),
            )
            .optional()
            .map_err(storage_error)?;
        if let Some(saved) = saved {
            if saved != raw_roots {
                return Err("This run already owns plugins from another scope. Start a fresh run after changing workspaces.".into());
            }
            let mut statement = tx
                .prepare("SELECT data FROM plugin_bundle_pins WHERE owner=?1 ORDER BY installation")
                .map_err(storage_error)?;
            let rows = statement
                .query_map([owner], |r| r.get::<_, String>(0))
                .map_err(storage_error)?;
            return rows
                .map(|raw| {
                    let raw = raw.map_err(storage_error)?;
                    let binding: Binding = serde_json::from_str(&raw).map_err(storage_error)?;
                    binding.validate()?;
                    Ok(binding)
                })
                .collect();
        }
        let mut bindings = Vec::new();
        let mut namespaces = std::collections::BTreeSet::new();
        for root in &roots {
            for installation in list(&tx, root)?.into_iter().filter(|i| i.enabled) {
                if !namespaces.insert(installation.namespace.clone()) {
                    return Err(format!("Plugin {} is enabled in both Global and this project. Disable one copy in Plugins before sending; neither silently overrides the other.", installation.namespace));
                }
                bindings.push(Binding {
                    installation: installation.id,
                    revision: installation.revision,
                    root: root.clone(),
                    namespace: installation.namespace,
                    version: installation
                        .active_digest
                        .as_ref()
                        .and_then(|digest| {
                            installation
                                .versions
                                .iter()
                                .find(|v| &v.snapshot.digest == digest)
                        })
                        .ok_or("Enabled plugin has no retained active version.")?
                        .clone(),
                    disabled_skills: installation.disabled_skills,
                });
            }
        }
        bindings.sort_by(|a, b| a.installation.cmp(&b.installation));
        tx.execute(
            "INSERT INTO plugin_pin_groups(owner,roots) VALUES(?1,?2)",
            params![owner, raw_roots],
        )
        .map_err(storage_error)?;
        for binding in &bindings {
            let raw = serde_json::to_string(binding).map_err(storage_error)?;
            tx.execute("INSERT INTO plugin_bundle_pins(owner,installation,digest,archive_digest,data) VALUES(?1,?2,?3,?4,?5)",
                params![owner,binding.installation,binding.version.snapshot.digest,binding.version.source.archive_digest,raw]).map_err(storage_error)?;
        }
        tx.commit().map_err(storage_error)?;
        Ok(bindings)
    }

    pub(super) fn finish_plugin_bundles(&self, owner: &str) -> Result<(), String> {
        owner_valid(owner)?;
        self.lock()?
            .execute("DELETE FROM plugin_pin_groups WHERE owner=?1", [owner])
            .map_err(storage_error)?;
        Ok(())
    }

    pub(super) fn clear_plugin_bundle_pins(&self) -> Result<(), String> {
        // Called by the exclusive app owner after run interruption recovery.
        // It releases resource references only; no installed service is resumed.
        self.lock()?
            .execute("DELETE FROM plugin_pin_groups", [])
            .map_err(storage_error)?;
        Ok(())
    }

    pub(super) fn unused_plugin_resources(
        &self,
        digests: &[String],
        archive: bool,
    ) -> Result<Vec<String>, String> {
        if digests.is_empty() {
            return Ok(vec![]);
        }
        if digests.len() > 512
            || digests
                .iter()
                .any(|digest| !dolores_core::skill_packages::valid_digest(digest))
        {
            return Err("Choose up to 512 exact plugin resource identities.".into());
        }
        let connection = self.lock()?;
        let (field, pin) = if archive {
            ("$.source.archiveDigest", "archive_digest")
        } else {
            ("$.snapshot.digest", "digest")
        };
        // Only fixed column names above can enter the statement. EXCEPT treats
        // candidate arrays as sets and applies one snapshot across all scopes.
        let query = format!(
            "SELECT value FROM json_each(?1)
             EXCEPT SELECT json_extract(v.value, ?2)
               FROM plugin_installations i, json_each(i.data, '$.versions') v
             EXCEPT SELECT {pin} FROM plugin_bundle_pins
             ORDER BY 1"
        );
        let mut statement = connection.prepare(&query).map_err(storage_error)?;
        let raw = serde_json::to_string(digests).map_err(storage_error)?;
        let rows = statement
            .query_map(params![raw, field], |row| row.get(0))
            .map_err(storage_error)?;
        rows.map(|row| row.map_err(storage_error)).collect()
    }

    pub(super) fn plugin_referenced(&self, digest: &str, archive: bool) -> Result<bool, String> {
        if !dolores_core::skill_packages::valid_digest(digest) {
            return Err("Choose an exact plugin resource identity.".into());
        }
        let connection = self.lock()?;
        let query = if archive {
            "SELECT EXISTS(SELECT 1 FROM plugin_installations i,json_each(i.data,'$.versions') v WHERE json_extract(v.value,'$.source.archiveDigest')=?1)
                OR EXISTS(SELECT 1 FROM plugin_bundle_pins WHERE archive_digest=?1)"
        } else {
            "SELECT EXISTS(SELECT 1 FROM plugin_installations i,json_each(i.data,'$.versions') v WHERE json_extract(v.value,'$.snapshot.digest')=?1)
                OR EXISTS(SELECT 1 FROM plugin_bundle_pins WHERE digest=?1)"
        };
        connection
            .query_row(query, [digest], |r| r.get(0))
            .map_err(storage_error)
    }
}

#[cfg(test)]
mod tests;
