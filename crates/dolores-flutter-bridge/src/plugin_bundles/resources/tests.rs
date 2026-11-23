use super::*;
use crate::plugin_bundles::{inspect, Tree};
use dolores_core::{
    plugin_bundles::{Ecosystem, Installation, Source, SourceKind, Version},
    skill_packages::GLOBAL_ROOT,
};

fn install(profile: &Path, store: &Arc<dyn SessionStore>, text: &str) -> Installation {
    let mut tree = Tree::default();
    tree.insert(
        "plugin.json",
        Some(br#"{"name":"example","version":"1"}"#.to_vec()),
    )
    .unwrap();
    for name in ["first", "second"] {
        tree.insert(&format!("skills/{name}/SKILL.md"),Some(format!("---\nname: {name}\ndescription: Review project\n---\n{text}\nRead ../second/SKILL.md.\n").into_bytes())).unwrap();
    }
    tree.insert(
        "shared/check.md",
        Some("Public reference 世界\n".repeat(600).into_bytes()),
    )
    .unwrap();
    tree.insert("shared/icon.bin", Some(vec![0, 1, 255]))
        .unwrap();
    let inspected = inspect(Ecosystem::Codex, tree).unwrap();
    Cache::open(profile).unwrap().publish(&inspected).unwrap();
    let version = Version {
        snapshot: inspected.snapshot,
        source: Source {
            kind: SourceKind::Directory,
            location: profile.to_string_lossy().into(),
            revision: None,
            subdirectory: None,
            archive_digest: None,
        },
        installed_at: 1,
        build: None,
    };
    let plugin = Installation {
        schema: 1,
        id: "installation".into(),
        root: GLOBAL_ROOT.into(),
        namespace: "example".into(),
        ecosystem: Ecosystem::Codex,
        revision: 1,
        enabled: true,
        active_digest: Some(version.snapshot.digest.clone()),
        disabled_skills: Default::default(),
        versions: vec![version],
    };
    store.save_plugin_installation(&plugin, None).unwrap();
    plugin
}
fn store(profile: &Path) -> Arc<dyn SessionStore> {
    Arc::new(dolores_store_sqlite::SqliteStore::open(&profile.join("state.db")).unwrap())
}
async fn call(reader: &Reader, arguments: Value) -> Result<Value, String> {
    let call = ToolCall {
        id: "fixture".into(),
        name: "read_plugin_skill".into(),
        arguments: arguments.to_string(),
    };
    let request = reader.prepare(&call)?;
    serde_json::from_str(&reader.invoke(&request, CancellationToken::new()).await?)
        .map_err(|_| "Result JSON unavailable.".into())
}

#[tokio::test]
async fn native_reader_keeps_exact_namespaced_skill_text_sibling_resources_and_pages() {
    let profile = tempfile::tempdir().unwrap();
    let store = store(profile.path());
    install(profile.path(), &store, "Use the exact public fixture");
    let reader = Reader::admit(profile.path(), store, "run", &[GLOBAL_ROOT.into()])
        .unwrap()
        .unwrap();
    let catalogue = call(&reader, json!({"operation":"list"})).await.unwrap();
    assert_eq!(catalogue["items"][0]["skill"], "example:first");
    let first = call(
        &reader,
        json!({"operation":"skill","skill":"example:first"}),
    )
    .await
    .unwrap();
    assert!(first["text"]
        .as_str()
        .unwrap()
        .contains("Use the exact public fixture"));
    assert_eq!(first["executes"], false);
    assert_eq!(first["doloresAdaptation"]["schema"], 1);
    let sibling = call(
        &reader,
        json!({"operation":"resource","skill":"example:first","path":"../second/SKILL.md"}),
    )
    .await
    .unwrap();
    assert!(sibling["text"].as_str().unwrap().contains("name: second"));
    let mut offset = 0;
    let mut text = String::new();
    loop {
        let page=call(&reader,json!({"operation":"resource","skill":"example:first","path":"../../shared/check.md","offset":offset})).await.unwrap();
        text.push_str(page["text"].as_str().unwrap());
        if page["hasMore"] == false {
            break;
        }
        offset = page["nextOffset"].as_u64().unwrap();
    }
    assert_eq!(text, "Public reference 世界\n".repeat(600));
    let binary = call(
        &reader,
        json!({"operation":"resource","skill":"example:first","path":"../../shared/icon.bin"}),
    )
    .await
    .unwrap();
    assert_eq!(binary["binary"], true);
    assert!(binary.get("text").is_none());
    for args in [
        json!({"operation":"skill","skill":"other:first"}),
        json!({"operation":"resource","skill":"example:first","path":"../../../outside"}),
        json!({"operation":"list","namespace":"missing"}),
    ] {
        assert!(call(&reader, args).await.is_err());
    }
}

#[tokio::test]
async fn removal_disable_and_rollback_do_not_substitute_an_active_run_snapshot() {
    let profile = tempfile::tempdir().unwrap();
    let store = store(profile.path());
    let mut plugin = install(profile.path(), &store, "Pinned original");
    let first = Reader::admit(
        profile.path(),
        store.clone(),
        "run-first",
        &[GLOBAL_ROOT.into()],
    )
    .unwrap()
    .unwrap();
    plugin.revision = 2;
    plugin.disabled_skills.insert("second".into());
    store.save_plugin_installation(&plugin, Some(1)).unwrap();
    let next = Reader::admit(
        profile.path(),
        store.clone(),
        "run-next",
        &[GLOBAL_ROOT.into()],
    )
    .unwrap()
    .unwrap();
    assert!(
        call(&next, json!({"operation":"skill","skill":"example:second"}))
            .await
            .unwrap_err()
            .contains("disabled")
    );
    assert!(call(
        &next,
        json!({"operation":"resource","skill":"example:first","path":"../second/SKILL.md"})
    )
    .await
    .unwrap_err()
    .contains("disabled"));
    assert!(call(
        &first,
        json!({"operation":"skill","skill":"example:second"})
    )
    .await
    .is_ok());
    store.remove_plugin_installation(&plugin.id, 2).unwrap();
    assert!(store
        .plugin_bundle_referenced(&plugin.versions[0].snapshot.digest, false)
        .unwrap());
    assert!(Reader::admit(
        profile.path(),
        store.clone(),
        "run-new",
        &[GLOBAL_ROOT.into()]
    )
    .unwrap()
    .is_none());
    assert!(
        call(&first, json!({"operation":"skill","skill":"example:first"}))
            .await
            .unwrap()["text"]
            .as_str()
            .unwrap()
            .contains("Pinned original")
    );
    drop(first);
    drop(next);
    assert!(!store
        .plugin_bundle_referenced(&plugin.versions[0].snapshot.digest, false)
        .unwrap());
}

#[tokio::test]
async fn changed_after_review_cancel_and_tampered_requests_preserve_the_original_error() {
    let profile = tempfile::tempdir().unwrap();
    let store = store(profile.path());
    let plugin = install(profile.path(), &store, "Pinned original");
    let reader = Reader::admit(profile.path(), store.clone(), "run", &[GLOBAL_ROOT.into()])
        .unwrap()
        .unwrap();
    let call = ToolCall {
        id: "fixture".into(),
        name: spec().name,
        arguments: json!({"operation":"skill","skill":"example:first"}).to_string(),
    };
    let request = reader.prepare(&call).unwrap();
    let cancel = CancellationToken::new();
    cancel.cancel();
    assert!(reader.invoke(&request, cancel).await.is_err());
    let mut changed = request.clone();
    changed.target = "example:second".into();
    assert!(reader
        .invoke(&changed, CancellationToken::new())
        .await
        .unwrap_err()
        .contains("changed"));
    let path = Cache::open(profile.path())
        .unwrap()
        .payload_path(&plugin.versions[0].snapshot.digest)
        .unwrap();
    std::fs::write(
        path.join("skills/first/SKILL.md"),
        "Keep changed user resource",
    )
    .unwrap();
    assert!(reader
        .invoke(&request, CancellationToken::new())
        .await
        .unwrap_err()
        .contains("Pinned plugin resource changed"));
    assert!(Reader::admit(
        profile.path(),
        store.clone(),
        "new-run",
        &[GLOBAL_ROOT.into()]
    )
    .is_err());
    drop(reader);
    assert!(store
        .plugin_bundle_referenced(&plugin.versions[0].snapshot.digest, false)
        .unwrap());
    store.remove_plugin_installation(&plugin.id, 1).unwrap();
    assert!(!store
        .plugin_bundle_referenced(&plugin.versions[0].snapshot.digest, false)
        .unwrap());
    assert_eq!(
        std::fs::read_to_string(path.join("skills/first/SKILL.md")).unwrap(),
        "Keep changed user resource"
    );
}
