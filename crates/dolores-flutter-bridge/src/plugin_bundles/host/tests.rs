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
    .contains("no portable skills or supported DSH service entrypoints"));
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

#[test]
fn retained_cleanup_rechecks_references_and_preserves_changed_files() {
    let profile = tempfile::tempdir().unwrap();
    let (engine, store) = setup(profile.path());
    let cache = Cache::open(profile.path()).unwrap();
    let input = source(profile.path(), "1");
    let deep = input.join("a/b/c/d/e/f/g/h/i/j/k");
    std::fs::create_dir_all(&deep).unwrap();
    std::fs::write(deep.join("example.txt"), "maximum supported depth").unwrap();
    let original = super::super::inspect_directory(Ecosystem::Codex, &input).unwrap();
    let digest = original.snapshot.digest.clone();
    let payload = cache.publish(&original).unwrap();
    let archive = cache
        .retain_archive(b"exact downloaded package bytes")
        .unwrap();
    assert_eq!(
        call(&engine, Request::List).unwrap()["unused"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    let review = |kind, digest: &str| {
        call(
            &engine,
            Request::ReviewUnused {
                kind,
                digest: digest.into(),
            },
        )
    };
    let remove = |saved: &Value| {
        call(
            &engine,
            Request::RemoveRecovery {
                token: saved["token"].as_str().unwrap().into(),
            },
        )
    };
    let reviewed = review(CachedKind::Content, &digest).unwrap();

    let token = inspect(&engine, source(profile.path(), "1"));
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
    assert!(remove(&reviewed).unwrap_err().contains("referenced"));
    let plugin = installed(
        &call(
            &engine,
            Request::Activate {
                id: plugin.id,
                revision: plugin.revision,
                digest: digest.clone(),
                enabled: true,
            },
        )
        .unwrap(),
    );
    let roots = [GLOBAL_ROOT.into()];
    store.pin_plugin_bundles("held-run", &roots).unwrap();
    call(
        &engine,
        Request::Remove {
            id: plugin.id,
            revision: plugin.revision,
        },
    )
    .unwrap();
    assert!(review(CachedKind::Content, &digest)
        .unwrap_err()
        .contains("active run"));
    store.release_plugin_bundles("held-run").unwrap();
    let reviewed = review(CachedKind::Content, &digest).unwrap();
    let added = payload.join("notes.txt");
    std::fs::write(&added, "user notes").unwrap();
    assert!(remove(&reviewed).is_err());
    assert_eq!(std::fs::read_to_string(&added).unwrap(), "user notes");
    std::fs::remove_file(added).unwrap();
    remove(&review(CachedKind::Content, &digest).unwrap()).unwrap();
    assert!(!payload.exists());

    let reviewed = review(CachedKind::Archive, &archive).unwrap();
    let file = profile
        .path()
        .join("plugin-bundles/archives")
        .join(&archive);
    std::fs::write(&file, "modified source archive").unwrap();
    assert!(remove(&reviewed).is_err());
    assert_eq!(
        std::fs::read_to_string(&file).unwrap(),
        "modified source archive"
    );
    std::fs::write(&file, "exact downloaded package bytes").unwrap();
    remove(&review(CachedKind::Archive, &archive).unwrap()).unwrap();
    assert!(!file.exists());
}

#[cfg(windows)]
#[test]
#[ignore = "requires Windows Node isolation and a direct Node executable on PATH"]
fn approved_build_cancels_and_retries_without_publishing_partial_output() {
    let profile = tempfile::tempdir().unwrap();
    let (mut engine, store) = setup(profile.path());
    let host =
        dolores_tools_command::isolation::Host::open(&profile.path().join("isolation")).unwrap();
    engine.isolation_host = Some(host.clone());
    let root = profile.path().join("dsh-source");
    std::fs::create_dir(&root).unwrap();
    std::fs::write(profile.path().join("private.txt"), "fixture secret").unwrap();
    std::fs::write(
        root.join("package.json"),
        json!({
            "name":"fixture-build", "version":"1.0.0", "main":"lib/index.js", "dsh":{},
            "scripts":{"build":"node ./build.mjs"},
        })
        .to_string(),
    )
    .unwrap();
    std::fs::write(
        root.join("build.mjs"),
        r#"
        import fs from 'node:fs';
        try {
          fs.readFileSync('../../../../private.txt');
          throw new Error('Private fixture was readable');
        } catch (error) {
          if (error.code !== 'EACCES' && error.code !== 'EPERM') throw error;
        }
        fs.writeFileSync('started.txt', 'build started');
        setTimeout(() => {
          fs.mkdirSync('lib');
          fs.writeFileSync('lib/index.js', 'export default {};');
        }, 2000);
    "#,
    )
    .unwrap();
    let id = call(
        &engine,
        Request::Inspect {
            ecosystem: Ecosystem::Dsh,
            source: acquisition::Request::Directory { path: root.clone() },
        },
    )
    .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let poll = || call(&engine, Request::Poll { id: id.clone() }).unwrap();
    let wait = || {
        let start = Instant::now();
        loop {
            let value = poll();
            if value["running"] == false {
                return value;
            }
            assert!(start.elapsed() < Duration::from_secs(45), "{value}");
            std::thread::sleep(Duration::from_millis(15));
        }
    };
    let before = wait();
    assert!(before["error"].is_null(), "{before}");
    assert!(before["review"]["buildProblem"].is_null(), "{before}");
    assert_eq!(before["review"]["buildPlan"]["output"], "lib/index.js");
    let token = before["review"]["token"].as_str().unwrap().to_owned();
    let install = || {
        call(
            &engine,
            Request::Install {
                token: token.clone(),
                installation: None,
                expected: None,
            },
        )
    };
    let build = || {
        call(
            &engine,
            Request::Build {
                token: token.clone(),
                installation: None,
                expected: None,
            },
        )
    };
    assert!(install().unwrap_err().contains("Build the reviewed plugin"));
    assert!(store.plugin_installations(GLOBAL_ROOT).unwrap().is_empty());
    build().unwrap();
    let cache = Cache::open(profile.path()).unwrap();
    let start = Instant::now();
    loop {
        if cache.retained_stages().unwrap().iter().any(|stage| {
            profile
                .path()
                .join("plugin-bundles/staging")
                .join(stage)
                .join("payload/started.txt")
                .is_file()
        }) {
            break;
        }
        let value = poll();
        assert_eq!(value["running"], true, "{value}");
        assert!(start.elapsed() < Duration::from_secs(25), "{value}");
        std::thread::sleep(Duration::from_millis(15));
    }
    call(&engine, Request::Cancel { id: id.clone() }).unwrap();
    let stopped = wait();
    assert!(!stopped["error"].is_null(), "{stopped}");
    assert!(stopped["review"]["built"].is_null(), "{stopped}");
    assert!(store.plugin_installations(GLOBAL_ROOT).unwrap().is_empty());
    assert_eq!(host.pending_cleanup().unwrap(), 0);
    let failed = cache.retained_stages().unwrap().pop().unwrap();
    assert_eq!(
        Cache::recovery_status(profile.path(), &failed).unwrap()["phase"],
        "canceled"
    );

    build().unwrap();
    let built = wait();
    assert!(built["error"].is_null(), "{built}");
    assert!(
        built["review"]["built"]["nodeVersion"].is_string(),
        "{built}"
    );
    let ready = built["review"]["buildStage"].as_str().unwrap();
    assert!(cache.retained_stages().unwrap().contains(&ready.to_owned()));
    let version = installed(&install().unwrap()).versions.remove(0);
    assert_eq!(
        version.build.unwrap().input_digest,
        before["review"]["snapshot"]["digest"]
    );
    cache.verify(&version.snapshot).unwrap();
    assert!(!root.join("lib").exists());
    let stages = cache.retained_stages().unwrap();
    assert_eq!(stages.len(), 2);
    assert!(stages.contains(&failed) && stages.contains(&ready.to_owned()));
    assert_eq!(host.pending_cleanup().unwrap(), 0);
    let (interrupted, _, _) = cache.build_stage().unwrap();
    assert_eq!(
        Cache::recovery_status(profile.path(), &interrupted).unwrap()["phase"],
        "interrupted"
    );
}
