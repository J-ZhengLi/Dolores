use super::*;
use crate::{connection::testing::MemoryCredentials, Command};
use dolores_core::SessionStore;
use dolores_store_sqlite::SqliteStore;
use std::{path::Path, sync::Arc};

fn setup(profile: &Path) -> (Engine, Arc<SqliteStore>) {
    let store = Arc::new(SqliteStore::open(&profile.join("state.db")).unwrap());
    store.create("task").unwrap();
    store.save_draft("task", "Keep unsent 世界").unwrap();
    let mut engine = Engine::new(store.clone(), Arc::new(MemoryCredentials::default())).unwrap();
    engine.workspace_directory = Some(profile.join("workspaces"));
    (engine, store)
}
fn call(engine: &Engine, request: Request) -> Result<Value, String> {
    engine.call(Command::PluginBundles {
        session: "task".into(),
        scope: SkillScope::Global,
        request,
    })
}
fn source(profile: &Path, version: &str) -> PathBuf {
    let root = profile.join(format!("source-{version}"));
    std::fs::create_dir_all(root.join("skills/review")).unwrap();
    std::fs::write(
        root.join("plugin.json"),
        json!({"name":"example","version":version}).to_string(),
    )
    .unwrap();
    std::fs::write(root.join("skills/review/SKILL.md"),format!("---\nname: review\ndescription: Review code\n---\nVersion {version}. Inspect references before using them.")).unwrap();
    root
}
fn inspect(engine: &Engine, path: PathBuf) -> String {
    let job = call(
        engine,
        Request::Inspect {
            ecosystem: Ecosystem::Codex,
            source: acquisition::Request::Directory { path },
        },
    )
    .unwrap();
    let id = job["id"].as_str().unwrap().to_owned();
    let start = Instant::now();
    loop {
        let result = call(engine, Request::Poll { id: id.clone() }).unwrap();
        if result["running"] == false {
            assert!(result["error"].is_null(), "{result}");
            return result["review"]["token"].as_str().unwrap().into();
        }
        assert!(start.elapsed() < Duration::from_secs(5));
        std::thread::sleep(Duration::from_millis(10));
    }
}
fn installed(result: &Value) -> Installation {
    serde_json::from_value(result["installation"].clone()).unwrap()
}

#[test]
fn installs_once_updates_explicitly_and_rolls_back_without_changing_running_resources() {
    let profile = tempfile::tempdir().unwrap();
    let (engine, store) = setup(profile.path());
    let token = inspect(&engine, source(profile.path(), "1"));
    let first = call(
        &engine,
        Request::Install {
            token,
            installation: None,
            expected: None,
        },
    )
    .unwrap();
    assert_eq!(first["status"], "installed");
    let mut plugin = installed(&first);
    let first_digest = plugin.versions[0].snapshot.digest.clone();
    plugin = installed(
        &call(
            &engine,
            Request::Activate {
                id: plugin.id.clone(),
                revision: plugin.revision,
                digest: first_digest.clone(),
                enabled: true,
            },
        )
        .unwrap(),
    );
    let roots = [GLOBAL_ROOT.into()];
    let original = store.pin_plugin_bundles("running", &roots).unwrap();
    let token = inspect(&engine, source(profile.path(), "2"));
    assert!(call(
        &engine,
        Request::Install {
            token: token.clone(),
            installation: None,
            expected: None
        }
    )
    .unwrap_err()
    .contains("namespace"));
    plugin = installed(
        &call(
            &engine,
            Request::Install {
                token,
                installation: Some(plugin.id.clone()),
                expected: Some(plugin.revision),
            },
        )
        .unwrap(),
    );
    assert_eq!(plugin.active_digest.as_deref(), Some(first_digest.as_str()));
    let second_digest = plugin.versions[1].snapshot.digest.clone();
    plugin = installed(
        &call(
            &engine,
            Request::Activate {
                id: plugin.id.clone(),
                revision: plugin.revision,
                digest: second_digest,
                enabled: true,
            },
        )
        .unwrap(),
    );
    assert_eq!(
        store.pin_plugin_bundles("running", &roots).unwrap(),
        original
    );
    plugin = installed(
        &call(
            &engine,
            Request::Activate {
                id: plugin.id.clone(),
                revision: plugin.revision,
                digest: first_digest,
                enabled: true,
            },
        )
        .unwrap(),
    );
    plugin = installed(
        &call(
            &engine,
            Request::SetSkill {
                id: plugin.id.clone(),
                revision: plugin.revision,
                name: "review".into(),
                enabled: false,
            },
        )
        .unwrap(),
    );
    assert_eq!(status(&plugin), "unavailable");
    assert!(store.pin_plugin_bundles("running", &roots).unwrap()[0]
        .disabled_skills
        .is_empty());
    let removed = call(
        &engine,
        Request::Remove {
            id: plugin.id,
            revision: plugin.revision,
        },
    )
    .unwrap();
    assert_eq!(removed["removed"], true);
    assert!(!removed["warnings"].as_array().unwrap().is_empty());
    Cache::open(profile.path())
        .unwrap()
        .verify(&original[0].version.snapshot)
        .unwrap();
    assert_eq!(store.saved_draft("task").unwrap(), "Keep unsent 世界");
}

#[test]
fn failed_catalogue_save_retries_reviewed_content_and_stale_edits_preserve_input() {
    let profile = tempfile::tempdir().unwrap();
    let (engine, store) = setup(profile.path());
    let token = inspect(&engine, source(profile.path(), "1"));
    let db = rusqlite::Connection::open(profile.path().join("state.db")).unwrap();
    db.execute_batch("CREATE TRIGGER refuse_plugin BEFORE INSERT ON plugin_installations BEGIN SELECT RAISE(ABORT,'fixture'); END;").unwrap();
    let error = call(
        &engine,
        Request::Install {
            token: token.clone(),
            installation: None,
            expected: None,
        },
    )
    .unwrap_err();
    assert!(error.contains("Retry Install"));
    assert!(store.plugin_installations(GLOBAL_ROOT).unwrap().is_empty());
    db.execute_batch("DROP TRIGGER refuse_plugin;").unwrap();
    let plugin = installed(
        &call(
            &engine,
            Request::Install {
                token,
                installation: None,
                expected: None,
            },
        )
        .unwrap(),
    );
    let token = inspect(&engine, source(profile.path(), "2"));
    call(
        &engine,
        Request::Activate {
            id: plugin.id.clone(),
            revision: plugin.revision,
            digest: plugin.versions[0].snapshot.digest.clone(),
            enabled: true,
        },
    )
    .unwrap();
    assert!(call(
        &engine,
        Request::Install {
            token,
            installation: Some(plugin.id),
            expected: Some(plugin.revision)
        }
    )
    .unwrap_err()
    .contains("catalogue changed"));
    assert_eq!(store.saved_draft("task").unwrap(), "Keep unsent 世界");
}

#[test]
fn review_tokens_are_scope_bound_expire_and_never_activate_executable_services() {
    let profile = tempfile::tempdir().unwrap();
    let (engine, store) = setup(profile.path());
    let path = profile.path().join("dsh");
    std::fs::create_dir(&path).unwrap();
    std::fs::write(
        path.join("package.json"),
        br#"{"name":"@example/dsh","version":"1","dsh":{},"scripts":{"install":"must-never-run"}}"#,
    )
    .unwrap();
    let job = call(
        &engine,
        Request::Inspect {
            ecosystem: Ecosystem::Dsh,
            source: acquisition::Request::Directory { path },
        },
    )
    .unwrap();
    let id = job["id"].as_str().unwrap().to_owned();
    let start = Instant::now();
    let token = loop {
        let result = call(&engine, Request::Poll { id: id.clone() }).unwrap();
        if result["running"] == false {
            break result["review"]["token"].as_str().unwrap().to_owned();
        }
        assert!(start.elapsed() < Duration::from_secs(5));
        std::thread::sleep(Duration::from_millis(10));
    };
    assert!(call(
        &engine,
        Request::Install {
            token: "wrong".into(),
            installation: None,
            expected: None
        }
    )
    .is_err());
    let plugin = installed(
        &call(
            &engine,
            Request::Install {
                token,
                installation: None,
                expected: None,
            },
        )
        .unwrap(),
    );
    assert!(call(
        &engine,
        Request::Activate {
            id: plugin.id,
            revision: plugin.revision,
            digest: plugin.versions[0].snapshot.digest.clone(),
            enabled: true
        }
    )
    .unwrap_err()
    .contains("executable services"));
    let token = inspect(&engine, source(profile.path(), "1"));
    engine
        .plugin_management
        .lock()
        .unwrap()
        .job
        .as_mut()
        .unwrap()
        .review
        .as_mut()
        .unwrap()
        .created = Instant::now() - Duration::from_secs(601);
    assert!(call(
        &engine,
        Request::Install {
            token,
            installation: None,
            expected: None
        }
    )
    .unwrap_err()
    .contains("expired"));
    assert_eq!(store.plugin_installations(GLOBAL_ROOT).unwrap().len(), 1);
}
