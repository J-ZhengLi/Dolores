use super::*;
use dolores_core::{
    plugin_bundles::*,
    skill_packages::{Resource, GLOBAL_ROOT},
};

fn version(n: u32) -> Version {
    let digest = format!("{n:064x}");
    Version {
        installed_at: 1,
        build: None,
        source: Source {
            kind: SourceKind::Archive,
            location: std::env::temp_dir()
                .join("public-plugin.zip")
                .to_string_lossy()
                .into(),
            revision: None,
            subdirectory: None,
            archive_digest: Some(digest.clone()),
        },
        snapshot: Snapshot {
            schema: 1,
            digest: digest.clone(),
            directories: vec!["skills".into(), "skills/first".into()],
            resources: vec![
                Resource {
                    path: "plugin.json".into(),
                    bytes: 2,
                    digest: digest.clone(),
                },
                Resource {
                    path: "skills/first/SKILL.md".into(),
                    bytes: 2,
                    digest,
                },
            ],
            manifest: Manifest {
                schema: 1,
                ecosystem: Ecosystem::Codex,
                format: "codex-portable-2026-10".into(),
                path: "plugin.json".into(),
                overlay: None,
                name: "example".into(),
                version: n.to_string(),
                description: "Public fixture".into(),
                license: Some("MIT".into()),
                skills: vec![Skill {
                    name: "first".into(),
                    path: "skills/first/SKILL.md".into(),
                    description: "Review a project".into(),
                }],
                onboarding_skill: None,
                components: vec![],
                dependencies: vec![],
                metadata: serde_json::json!({}),
            },
        },
    }
}
fn installed() -> Installation {
    Installation {
        schema: 1,
        id: "public-installation".into(),
        root: GLOBAL_ROOT.into(),
        namespace: "example".into(),
        ecosystem: Ecosystem::Codex,
        revision: 1,
        enabled: true,
        active_digest: Some(version(1).snapshot.digest),
        disabled_skills: Default::default(),
        versions: vec![version(1)],
    }
}

#[test]
fn upgrade_disable_remove_and_reopen_keep_each_run_on_its_original_version() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("state.db");
    let store = SqliteStore::open(&path).unwrap();
    let mut plugin = installed();
    store.save_plugin_installation(&plugin, None).unwrap();
    let roots = vec![GLOBAL_ROOT.to_owned()];
    let original = store.pin_plugin_bundles("run-1", &roots).unwrap();
    assert_eq!(original[0].version, version(1));
    plugin.revision = 2;
    plugin.versions.push(version(2));
    plugin.active_digest = Some(version(2).snapshot.digest);
    plugin.disabled_skills.insert("first".into());
    store.save_plugin_installation(&plugin, Some(1)).unwrap();
    assert_eq!(store.pin_plugin_bundles("run-1", &roots).unwrap(), original);
    let next = store.pin_plugin_bundles("run-2", &roots).unwrap();
    assert_eq!(next[0].version, version(2));
    assert!(next[0].disabled_skills.contains("first"));
    plugin.revision = 3;
    plugin.enabled = false;
    store.save_plugin_installation(&plugin, Some(2)).unwrap();
    assert!(store
        .pin_plugin_bundles("run-3", &roots)
        .unwrap()
        .is_empty());
    store.remove_plugin_installation(&plugin.id, 3).unwrap();
    assert!(store
        .plugin_bundle_referenced(&version(1).snapshot.digest, false)
        .unwrap());
    assert!(store
        .plugin_bundle_referenced(&version(2).snapshot.digest, true)
        .unwrap());
    drop(store);
    let store = SqliteStore::open(&path).unwrap();
    assert_eq!(store.pin_plugin_bundles("run-1", &roots).unwrap(), original);
    store.release_plugin_bundles("run-1").unwrap();
    assert!(!store
        .plugin_bundle_referenced(&version(1).snapshot.digest, false)
        .unwrap());
    assert!(store
        .plugin_bundle_referenced(&version(2).snapshot.digest, false)
        .unwrap());
    store.recover_plugin_bundle_pins().unwrap();
    assert!(!store
        .plugin_bundle_referenced(&version(2).snapshot.digest, false)
        .unwrap());
    assert!(store.plugin_installations(GLOBAL_ROOT).unwrap().is_empty());
}

#[test]
fn namespaces_stale_edits_and_changed_retained_versions_refuse_without_mutating() {
    let directory = tempfile::tempdir().unwrap();
    let store = SqliteStore::open(&directory.path().join("state.db")).unwrap();
    let original = installed();
    store.save_plugin_installation(&original, None).unwrap();
    let mut duplicate = original.clone();
    duplicate.id = "another-plugin".into();
    assert!(store
        .save_plugin_installation(&duplicate, None)
        .unwrap_err()
        .contains("namespace"));
    let mut changed = original.clone();
    changed.revision = 2;
    changed.versions[0].source.location =
        directory.path().join("other.zip").to_string_lossy().into();
    assert!(store
        .save_plugin_installation(&changed, Some(1))
        .unwrap_err()
        .contains("rewritten"));
    changed = original.clone();
    changed.revision = 3;
    assert!(store.save_plugin_installation(&changed, Some(2)).is_err());
    assert!(store.remove_plugin_installation(&original.id, 2).is_err());
    assert_eq!(
        store.plugin_installations(GLOBAL_ROOT).unwrap(),
        vec![original]
    );
}

#[test]
fn scope_collisions_do_not_shadow_and_failed_publication_keeps_previous_record() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("state.db");
    let store = SqliteStore::open(&path).unwrap();
    let global = installed();
    store.save_plugin_installation(&global, None).unwrap();
    let mut project = global.clone();
    project.id = "project-installation".into();
    project.root = directory.path().to_string_lossy().into();
    store.save_plugin_installation(&project, None).unwrap();
    assert!(store
        .pin_plugin_bundles("both", &[GLOBAL_ROOT.into(), project.root.clone()])
        .unwrap_err()
        .contains("both Global"));
    assert!(store
        .pin_plugin_bundles("both", &[GLOBAL_ROOT.into()])
        .is_ok());
    assert!(store
        .pin_plugin_bundles("both", &[project.root.clone()])
        .is_err());
    let db = Connection::open(&path).unwrap();
    db.execute_batch("CREATE TRIGGER refuse_plugin BEFORE UPDATE ON plugin_installations BEGIN SELECT RAISE(ABORT,'public fixture'); END;").unwrap();
    project.revision = 2;
    project.enabled = false;
    assert!(store.save_plugin_installation(&project, Some(1)).is_err());
    assert!(store.plugin_installations(&project.root).unwrap()[0].enabled);
    db.execute_batch("DROP TRIGGER refuse_plugin;").unwrap();
    store.save_plugin_installation(&project, Some(1)).unwrap();
    let pins = store
        .pin_plugin_bundles("resolved", &[GLOBAL_ROOT.into(), project.root])
        .unwrap();
    assert_eq!(pins.len(), 1);
    assert_eq!(pins[0].installation, global.id);
}

#[test]
fn schema_53_drafts_survive_additive_bundle_migration() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("state.db");
    let store = SqliteStore::open(&path).unwrap();
    store.create("task").unwrap();
    store
        .save_draft("task", "Keep my unsent draft 世界")
        .unwrap();
    drop(store);
    let db = Connection::open(&path).unwrap();
    db.execute_batch("DROP TABLE plugin_bundle_pins; DROP TABLE plugin_pin_groups; DROP TABLE plugin_installations; PRAGMA user_version=53;").unwrap();
    drop(db);
    let store = SqliteStore::open(&path).unwrap();
    assert_eq!(
        store.saved_draft("task").unwrap(),
        "Keep my unsent draft 世界"
    );
    store.save_plugin_installation(&installed(), None).unwrap();
    assert_eq!(store.plugin_installations(GLOBAL_ROOT).unwrap().len(), 1);
}
