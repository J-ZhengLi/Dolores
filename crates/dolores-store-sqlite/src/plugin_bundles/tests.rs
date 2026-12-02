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

fn installed_dsh() -> Installation {
    let mut plugin = installed();
    plugin.ecosystem = Ecosystem::Dsh;
    let manifest = &mut plugin.versions[0].snapshot.manifest;
    manifest.ecosystem = Ecosystem::Dsh;
    manifest.format = "dsh-package-2026-10".into();
    plugin
}

#[test]
fn plugin_storage_caps_and_version_checks_leave_a_reopenable_snapshot() {
    use dolores_core::plugin_state::{Operation, Owner, Unit};
    use serde_json::json;

    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("state.db");
    let store = SqliteStore::open(&path).unwrap();
    store.create("chat").unwrap();
    let epoch = store.recover_conversations().unwrap();
    let mut plugin = installed_dsh();
    store.save_plugin_installation(&plugin, None).unwrap();
    let installation = plugin.id.clone();
    let mut owner = Owner {
        installation: &installation,
        session: "chat",
        revision: 1,
        epoch,
        run: None,
    };
    let mut unit = Unit {
        name: "domain".into(),
        version: 1,
        tables: vec!["rows".into()],
        has_global: false,
        compatible_versions: vec![],
    };
    let put = |key: &str, value| Operation::Put {
        table: "rows".into(),
        key: key.into(),
        value,
    };
    store
        .plugin_state(&owner, &unit, put("kept", json!("original")))
        .unwrap();
    assert_eq!(
        store
            .plugin_state(&owner, &unit, put("kept", json!("x".repeat(128 * 1024))))
            .unwrap_err()
            .code,
        "malformed-medium"
    );
    unit.version = 2;
    assert_eq!(
        store
            .plugin_state(&owner, &unit, Operation::Load)
            .unwrap_err()
            .code,
        "version-mismatch"
    );
    unit.compatible_versions = vec![1];
    store
        .plugin_state(
            &owner,
            &unit,
            Operation::Delete {
                table: "rows".into(),
                keys: vec!["absent".into()],
            },
        )
        .unwrap();
    assert_eq!(
        store.plugin_state(&owner, &unit, Operation::Load).unwrap()["tables"]["rows"]["kept"],
        "original"
    );
    unit.version = 1;
    unit.compatible_versions.clear();
    assert!(store.plugin_state(&owner, &unit, Operation::Load).is_ok());
    plugin.revision = 2;
    store.save_plugin_installation(&plugin, Some(1)).unwrap();
    assert_eq!(
        store
            .plugin_state(&owner, &unit, put("kept", json!("stale")))
            .unwrap_err()
            .code,
        "closed"
    );
    drop(store);
    let reopened = SqliteStore::open(&path).unwrap();
    owner.revision = 2;
    owner.epoch = reopened.recover_conversations().unwrap();
    assert_eq!(
        reopened
            .plugin_state(&owner, &unit, Operation::Load)
            .unwrap()["tables"]["rows"]["kept"],
        "original"
    );
    reopened
        .remove_plugin_installation(&installation, 2)
        .unwrap();
    assert_eq!(
        reopened
            .plugin_state(&owner, &unit, Operation::Load)
            .unwrap_err()
            .code,
        "closed"
    );
    plugin.id = "fresh-installation".into();
    plugin.revision = 1;
    reopened.save_plugin_installation(&plugin, None).unwrap();
    owner.installation = &plugin.id;
    owner.revision = 1;
    assert_eq!(
        reopened
            .plugin_state(&owner, &unit, Operation::Load)
            .unwrap()["tables"]["rows"],
        json!({})
    );
}

#[test]
fn dsh_format_migration_is_atomic_and_rollback_retains_both_versions() {
    use dolores_core::plugin_state::{Operation, Owner, Unit};
    use serde_json::json;

    let profile = tempfile::tempdir().unwrap();
    let path = profile.path().join("state.db");
    let store = SqliteStore::open(&path).unwrap();
    store.create("chat").unwrap();
    let epoch = store.recover_conversations().unwrap();
    let mut plugin = installed_dsh();
    store.save_plugin_installation(&plugin, None).unwrap();
    let installation = plugin.id.clone();
    let mut owner = Owner {
        installation: &installation,
        session: "chat",
        revision: 1,
        epoch,
        run: None,
    };
    let unit = |version| Unit {
        name: "domain".into(),
        version,
        tables: vec!["rows".into()],
        has_global: false,
        compatible_versions: vec![],
    };
    let set = |value| Operation::Put {
        table: "rows".into(),
        key: "kept".into(),
        value,
    };
    store
        .plugin_state(&owner, &unit(1), set(json!("old")))
        .unwrap();

    let first = plugin.active_digest.clone();
    let mut update = version(2);
    update.snapshot.manifest.ecosystem = Ecosystem::Dsh;
    update.snapshot.manifest.format = "dsh-package-2026-10".into();
    let next = Some(update.snapshot.digest.clone());
    plugin.versions.push(update);
    plugin.active_digest = next.clone();
    plugin.revision = 2;
    store.save_plugin_installation(&plugin, Some(1)).unwrap();
    assert_eq!(
        store
            .plugin_state(&owner, &unit(1), Operation::Load)
            .unwrap_err()
            .code,
        "closed"
    );
    owner.revision = 2;

    let basis = store
        .plugin_state(&owner, &unit(2), Operation::InspectMigration)
        .unwrap();
    assert_eq!(basis["version"], 1);
    assert_eq!(basis["snapshot"]["tables"]["rows"]["kept"], "old");
    let replacement = json!({"tables":{"rows":{"kept":{"title":"old"}}},"global":null});
    let migrate = |digest: &str, snapshot| Operation::Migrate {
        from_version: 1,
        expected_digest: digest.into(),
        snapshot,
    };
    let expected = basis["digest"].as_str().unwrap();
    assert_eq!(
        store
            .plugin_state(&owner, &unit(2), migrate("stale", replacement.clone()))
            .unwrap_err()
            .code,
        "version-mismatch"
    );
    assert_eq!(
        store
            .plugin_state(
                &owner,
                &unit(2),
                migrate(expected, json!({"tables":{},"global":null}))
            )
            .unwrap_err()
            .code,
        "malformed-medium"
    );
    assert_eq!(
        store
            .plugin_state(&owner, &unit(2), Operation::InspectMigration)
            .unwrap(),
        basis
    );

    let receipt = store
        .plugin_state(&owner, &unit(2), migrate(expected, replacement.clone()))
        .unwrap();
    assert_eq!(receipt["version"], 2);
    assert_eq!(
        store
            .plugin_state(&owner, &unit(2), Operation::Load)
            .unwrap(),
        replacement
    );
    plugin.revision = 3;
    plugin.active_digest = first;
    store.save_plugin_installation(&plugin, Some(2)).unwrap();
    owner.revision = 3;
    assert_eq!(
        store
            .plugin_state(&owner, &unit(1), Operation::Load)
            .unwrap(),
        basis["snapshot"]
    );
    store
        .plugin_state(&owner, &unit(1), set(json!("edited after rollback")))
        .unwrap();
    drop(store);

    let store = SqliteStore::open(&path).unwrap();
    owner.epoch = store.recover_conversations().unwrap();
    assert_eq!(
        store
            .plugin_state(&owner, &unit(1), Operation::Load)
            .unwrap()["tables"]["rows"]["kept"],
        "edited after rollback"
    );
    plugin.revision = 4;
    plugin.active_digest = next;
    store.save_plugin_installation(&plugin, Some(3)).unwrap();
    owner.revision = 4;
    assert_eq!(
        store
            .plugin_state(&owner, &unit(2), Operation::Load)
            .unwrap(),
        replacement
    );
}

#[test]
fn plugin_journal_rotates_atomically_and_keeps_event_references() {
    use crate::plugin_events::{flush_with_limit, PAGE_EVENTS};
    use dolores_core::conversation::PluginJournal;
    use serde_json::json;

    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("state.db");
    let store = SqliteStore::open(&path).unwrap();
    store.create("chat").unwrap();
    let epoch = store.recover_conversations().unwrap();
    let plugin = installed_dsh();
    store.save_plugin_installation(&plugin, None).unwrap();

    let journal = PluginJournal {
        segment: "original-journal",
        session: "chat",
        installation: &plugin.id,
        revision: plugin.revision,
        epoch,
    };
    let base = 100;
    let event = |seq| {
        json!({"seq":seq,"time":3,"type":"agent/inbox/spliced",
        "data":{"target":"next-turn","start":0,"removedCount":u32::from(seq != base),
            "inserted":[{"id":"input","role":"user","content":[{"type":"text","text":"fixture"}]}]}})
    };
    let limit = event(base).to_string().len();
    {
        let mut db = store.lock().unwrap();
        assert_eq!(
            flush_with_limit(&mut db, &journal, base, &[event(base)], limit).unwrap(),
            base + 1
        );
        db.execute_batch(
            "DROP TABLE plugin_inbox_heads;
             DROP INDEX plugin_event_partitions;
             ALTER TABLE plugin_event_segments DROP COLUMN journal;
             PRAGMA user_version=56;",
        )
        .unwrap();
    }
    drop(store);
    let store = SqliteStore::open(&path).unwrap();
    assert_eq!(
        store.read_plugin_inbox(&journal).unwrap().next_turn[0]["id"],
        "input"
    );
    {
        let mut db = store.lock().unwrap();
        assert!(flush_with_limit(
            &mut db,
            &journal,
            base,
            &[event(base + 1), event(base + 3)],
            limit
        )
        .is_err());
        let partitions: usize = db
            .query_row("SELECT count(*) FROM plugin_event_segments", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(partitions, 1);

        let end = base + PAGE_EVENTS as u32;
        let accepted: Vec<_> = (base..=end).map(event).collect();
        assert_eq!(
            flush_with_limit(&mut db, &journal, base, &accepted, limit).unwrap(),
            end + 1
        );
        assert_eq!(
            flush_with_limit(&mut db, &journal, base, &accepted, limit).unwrap(),
            end + 1
        );
        let mut changed = event(base);
        changed["time"] = json!(4);
        assert!(flush_with_limit(&mut db, &journal, base, &[changed], limit).is_err());
    }
    store
        .check_plugin_event(&journal, base, "input", "fixture")
        .unwrap();
    store
        .check_plugin_event(&journal, base + 1, "input", "fixture")
        .unwrap();

    drop(store);
    let reopened = SqliteStore::open(&path).unwrap();
    let new_epoch = reopened.recover_conversations().unwrap();
    let reader = PluginJournal {
        segment: "reopened-journal",
        epoch: new_epoch,
        ..journal
    };
    let first = reopened.read_plugin_events(&reader, None, false).unwrap();
    assert_eq!(first.events.len(), PAGE_EVENTS);
    assert!(first
        .events
        .iter()
        .all(|item| item["segment"] == "original-journal"));
    let second = reopened
        .read_plugin_events(&reader, first.before.as_ref(), false)
        .unwrap();
    assert_eq!(
        second.events,
        vec![json!({"segment":"original-journal","event":event(base)})]
    );
    assert!(second.before.is_none());
    assert!(reopened
        .check_plugin_event(&reader, base, "input", "fixture")
        .is_err());
}

#[test]
fn grouped_plugin_admission_requires_all_durable_members_and_reserves_their_ids() {
    use dolores_core::conversation::{
        PluginEventRef, PluginJournal, PluginTurnInput, SourceIdentity,
    };
    use serde_json::json;
    use sha2::{Digest, Sha256};

    let (profile, store, mut lease, mut run) = crate::conversation_tests::fixture();
    let plugin = installed_dsh();
    store.save_plugin_installation(&plugin, None).unwrap();
    let journal = PluginJournal {
        segment: "grouped-journal",
        session: "chat",
        installation: &plugin.id,
        revision: plugin.revision,
        epoch: lease.execution.epoch,
    };
    let proof = |sequence| PluginEventRef {
        segment: journal.segment.into(),
        sequence,
    };
    let event = |seq, id: &str, text: &str| {
        json!({"seq":seq,"time":3,"type":"agent/inbox/spliced",
            "data":{"target":if id == "primary" { "next-turn" } else { "next-step" },"start":0,"removedCount":0,
                "inserted":[{"id":id,"role":"user","source":{"kind":"user"},
                "content":[{"type":"text","text":text}]}]}})
    };
    store
        .flush_plugin_events(&journal, 0, &[event(0, "primary", "wake")])
        .unwrap();
    lease.source_key = format!("plugin:{}:chat", plugin.id);
    lease.execution.accounting_owner = format!("plugin:{}", plugin.id);
    lease.execution.installation = Some(plugin.id.clone());
    lease.execution.installation_revision = Some(plugin.revision);
    lease.execution.source = SourceIdentity::Plugin {
        installation: plugin.id.clone(),
        revision: plugin.revision,
    };
    lease.input_key = "primary".into();
    lease.plugin_event = Some(proof(0));
    lease.plugin_inputs = vec![
        PluginTurnInput {
            message: "idle".into(),
            text: "idle note".into(),
            event: proof(1),
        },
        PluginTurnInput {
            message: "primary".into(),
            text: "wake".into(),
            event: proof(0),
        },
    ];
    run.input = "idle note\n\nwake".into();
    let digest = |text: &str| format!("sha256:{:x}", Sha256::digest(text.as_bytes()));
    lease.payload_digest = digest(&run.input);
    let error = store.begin_conversation_run(&run, &lease).unwrap_err();
    assert!(error.contains("Flush the DSH inbox event"), "{error}");
    assert!(store.runs("chat").unwrap().is_empty());
    assert!(store
        .conversation_receipt(&lease.source_key, "primary")
        .unwrap()
        .is_none());

    store
        .flush_plugin_events(&journal, 0, &[event(1, "idle", "idle note")])
        .unwrap();
    let remove = json!({"seq":2,"time":4,"type":"agent/inbox/spliced",
        "data":{"target":"next-step","start":0,"removedCount":1,"inserted":[]}});
    let mut invalid = event(3, "uncommitted", "Do not publish.");
    invalid["data"]["start"] = json!(42);
    assert!(store
        .flush_plugin_events(&journal, 0, &[remove.clone(), invalid])
        .is_err());
    assert_eq!(
        store.read_plugin_inbox(&journal).unwrap().next_step[0]["id"],
        "idle"
    );
    store.flush_plugin_events(&journal, 0, &[remove]).unwrap();
    let error = store.begin_conversation_run(&run, &lease).unwrap_err();
    assert!(error.contains("removed or replaced"), "{error}");
    assert!(store.runs("chat").unwrap().is_empty());
    store
        .flush_plugin_events(&journal, 0, &[event(3, "idle", "idle note")])
        .unwrap();
    lease.plugin_inputs[0].event = proof(3);
    store.begin_conversation_run(&run, &lease).unwrap();
    assert_eq!(
        store
            .conversation_receipt(&lease.source_key, "primary")
            .unwrap()
            .unwrap()
            .lease
            .plugin_inputs,
        lease.plugin_inputs
    );
    let mut survivor = event(4, "survivor", "Keep for an explicit wake.");
    survivor["data"]["start"] = json!(1);
    store.flush_plugin_events(&journal, 0, &[survivor]).unwrap();
    drop(store);

    let store = SqliteStore::open(&profile.path().join("conversation.db")).unwrap();
    lease.execution.epoch = store.recover_conversations().unwrap();
    let retry_journal = PluginJournal {
        segment: "retry-journal",
        epoch: lease.execution.epoch,
        ..journal
    };
    let recovered = store.read_plugin_inbox(&retry_journal).unwrap();
    assert_eq!(recovered.next_step.len(), 1);
    assert_eq!(recovered.next_step[0]["id"], "survivor");
    assert!(recovered.next_turn.is_empty());
    store
        .flush_plugin_events(&retry_journal, 0, &[event(0, "idle", "idle note")])
        .unwrap();
    run.id = uuid::Uuid::new_v4().to_string();
    run.input = "idle note".into();
    lease.execution.run = run.id.clone();
    lease.input_key = "idle".into();
    lease.payload_digest = digest(&run.input);
    lease.plugin_event = Some(PluginEventRef {
        segment: retry_journal.segment.into(),
        sequence: 0,
    });
    lease.plugin_inputs.clear();
    let error = store.begin_conversation_run(&run, &lease).unwrap_err();
    assert!(error.contains("already owns a native input"), "{error}");
    assert_eq!(store.runs("chat").unwrap().len(), 1);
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
