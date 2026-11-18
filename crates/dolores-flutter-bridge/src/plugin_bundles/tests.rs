use super::*;
use dolores_core::plugin_bundles::{ComponentKind, Support};
use serde_json::json;
use std::io::{Cursor, Write};

fn skill(name: &str) -> String {
    format!("---\nname: {name}\ndescription: Review a project\n---\nRead ../second/SKILL.md then ../../shared/check.md.\n")
}
fn base() -> Tree {
    let mut tree = Tree::default();
    for (path, bytes) in [
        (".codex-plugin/plugin.json", br#"{"name":"example","version":"1.0","skills":"./skills/","hooks":{}}"#.to_vec()),
        ("skills/first/SKILL.md", skill("first").into_bytes()),
        ("skills/second/SKILL.md", skill("second").into_bytes()),
        ("shared/check.md", "Read this public fixture 世界".as_bytes().to_vec()),
        ("hooks/hooks.json", br#"{"hooks":{"SessionStart":[{"hooks":[{"type":"command","command":"never-run-fixture"}]}]}}"#.to_vec()),
    ] { tree.insert(path, Some(bytes)).unwrap(); }
    tree
}
fn zip(files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut archive = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (path, bytes) in files {
        archive
            .start_file(
                *path,
                zip::write::SimpleFileOptions::default()
                    .compression_method(zip::CompressionMethod::Deflated),
            )
            .unwrap();
        archive.write_all(bytes).unwrap();
    }
    archive.finish().unwrap().into_inner()
}
fn tar(files: &[(&str, &[u8])]) -> Vec<u8> {
    let gzip = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    let mut archive = tar::Builder::new(gzip);
    for (path, bytes) in files {
        let mut header = tar::Header::new_gnu();
        header.set_size(bytes.len() as u64);
        header.set_mode(0o644);
        header.set_cksum();
        archive.append_data(&mut header, *path, *bytes).unwrap();
    }
    archive.into_inner().unwrap().finish().unwrap()
}

#[test]
fn legacy_manifest_keeps_all_skills_and_explicitly_empty_hooks() {
    let result = inspect(Ecosystem::Codex, base()).unwrap();
    assert_eq!(result.snapshot.manifest.skills.len(), 2);
    assert_eq!(
        result.snapshot.manifest.components[0].support,
        Support::Empty
    );
    assert_eq!(
        result.snapshot.manifest.components[0].declaration,
        json!({})
    );
    assert_eq!(
        result.tree.get("skills/first/SKILL.md").unwrap(),
        skill("first").as_bytes()
    );
    assert!(result.tree.get("hooks/hooks.json").is_some());
    assert_eq!(
        result.snapshot.manifest.format,
        "codex-legacy-fallback-2026-10"
    );
    result.snapshot.validate().unwrap();
}

#[test]
fn bundle_metadata_names_and_resource_folders_remain_independent() {
    let mut tree = base();
    let exact = skill("declared-name");
    tree.insert(
        "skills/resource-folder/SKILL.md",
        Some(exact.clone().into_bytes()),
    )
    .unwrap();
    let inspected = inspect(Ecosystem::Codex, tree).unwrap();
    let selected = inspected
        .snapshot
        .manifest
        .skills
        .iter()
        .find(|s| s.name == "declared-name")
        .unwrap();
    assert_eq!(selected.path, "skills/resource-folder/SKILL.md");
    assert_eq!(
        inspected.tree.get(&selected.path).unwrap(),
        exact.as_bytes()
    );
    assert!(dolores_tools_fs::parse_skill_document("resource-folder", exact).is_err());
}

#[test]
fn portable_identity_and_components_win_and_inline_overlay_is_not_merged() {
    let mut tree = base();
    tree.insert(
        "plugin.json",
        Some(
            br#"{"name":"portable","version":"2","extensions":{"com.openai":{"hooks":{}}}}"#
                .to_vec(),
        ),
    )
    .unwrap();
    tree.insert("mcp.json", Some(br#"{"mcpServers":{"portable":{"type":"streamable-http","url":"https://example.invalid/mcp"}}}"#.to_vec())).unwrap();
    tree.insert(".mcp.json", Some(b"invalid ignored fallback".to_vec()))
        .unwrap();
    let result = inspect(Ecosystem::Codex, tree).unwrap();
    let manifest = result.snapshot.manifest;
    assert_eq!(manifest.name, "portable");
    assert_eq!(manifest.version, "2");
    assert_eq!(manifest.overlay.as_deref(), Some("plugin.json"));
    assert_eq!(manifest.skills.len(), 2);
    assert_eq!(manifest.components[0].support, Support::Empty);
    assert_eq!(manifest.components[1].paths, ["mcp.json"]);
    assert_eq!(manifest.components[1].support, Support::Unavailable);
}

#[test]
fn fallback_settings_do_not_change_portable_identity_or_default_skill_root() {
    let mut tree = Tree::default();
    tree.insert(
        "plugin.json",
        Some(br#"{"name":"canonical","version":"3"}"#.to_vec()),
    )
    .unwrap();
    tree.insert(
        ".codex-plugin/plugin.json",
        Some(
            br#"{"name":"legacy","skills":"./elsewhere/","hooks":{},"apps":"./missing.json"}"#
                .to_vec(),
        ),
    )
    .unwrap();
    tree.insert("skills/first/SKILL.md", Some(skill("first").into_bytes()))
        .unwrap();
    tree.insert(
        "elsewhere/second/SKILL.md",
        Some(skill("second").into_bytes()),
    )
    .unwrap();
    let result = inspect(Ecosystem::Codex, tree).unwrap();
    let manifest = result.snapshot.manifest;
    assert_eq!(manifest.name, "canonical");
    assert_eq!(
        manifest
            .skills
            .iter()
            .map(|s| s.name.as_str())
            .collect::<Vec<_>>(),
        ["first"]
    );
    assert_eq!(
        manifest.overlay.as_deref(),
        Some(".codex-plugin/plugin.json")
    );
    assert!(manifest
        .components
        .iter()
        .any(|c| c.kind == ComponentKind::Apps && c.reason.contains("missing.json")));
}

#[test]
fn invalid_unused_legacy_manifest_cannot_override_inline_settings() {
    let mut tree = Tree::default();
    tree.insert(
        "plugin.json",
        Some(br#"{"name":"canonical","extensions":{"com.openai":{}}}"#.to_vec()),
    )
    .unwrap();
    tree.insert(
        ".codex-plugin/plugin.json",
        Some(b"corrupt unused overlay".to_vec()),
    )
    .unwrap();
    inspect(Ecosystem::Codex, tree).unwrap();
    for declaration in [
        json!("../outside"),
        json!("./a/../outside"),
        json!(["./ok", "C:/private"]),
    ] {
        let mut tree = Tree::default();
        tree.insert(
            ".codex-plugin/plugin.json",
            Some(serde_json::to_vec(&json!({"name":"example","skills":declaration})).unwrap()),
        )
        .unwrap();
        assert!(inspect(Ecosystem::Codex, tree).is_err());
    }
}

#[test]
fn colliding_skill_names_and_unknown_onboarding_refuse() {
    for extra in [
        json!({"skills":["./skills/", "./other/"]}),
        json!({"skills":"./skills/", "onboardingSkill":"./skills/missing/SKILL.md"}),
    ] {
        let mut manifest = json!({"name":"example"});
        for (key, value) in extra.as_object().unwrap() {
            manifest[key] = value.clone();
        }
        let mut tree = Tree::default();
        tree.insert(
            ".codex-plugin/plugin.json",
            Some(serde_json::to_vec(&manifest).unwrap()),
        )
        .unwrap();
        tree.insert("skills/first/SKILL.md", Some(skill("first").into_bytes()))
            .unwrap();
        tree.insert("other/first/SKILL.md", Some(skill("first").into_bytes()))
            .unwrap();
        assert!(inspect(Ecosystem::Codex, tree).is_err());
    }
}

#[test]
fn archive_tree_identity_is_format_order_and_wrapper_independent() {
    let source = base();
    let unwrapped: Vec<_> = source
        .files()
        .iter()
        .map(|(p, b)| (p.as_str(), b.as_slice()))
        .collect();
    let wrapped: Vec<_> = unwrapped
        .iter()
        .rev()
        .map(|(p, b)| (format!("release/{p}"), *b))
        .collect();
    let wrapped: Vec<_> = wrapped.iter().map(|(p, b)| (p.as_str(), *b)).collect();
    let a = inspect_archive(Ecosystem::Codex, &zip(&unwrapped), None).unwrap();
    let b = inspect_archive(Ecosystem::Codex, &tar(&wrapped), None).unwrap();
    assert_eq!(a.snapshot, b.snapshot);
    assert_ne!(a.archive_digest, b.archive_digest);
    let directory = tempfile::tempdir().unwrap();
    for (path, bytes) in source.files() {
        let destination = directory.path().join(path);
        std::fs::create_dir_all(destination.parent().unwrap()).unwrap();
        std::fs::write(destination, bytes).unwrap();
    }
    std::fs::create_dir(directory.path().join(".git")).unwrap();
    std::fs::write(
        directory.path().join(".git/config"),
        "Public git config fixture, excluded",
    )
    .unwrap();
    let c = inspect_directory(Ecosystem::Codex, directory.path()).unwrap();
    assert_eq!(a.snapshot, c.snapshot);
}

#[test]
fn archives_reject_escape_collisions_links_and_interrupted_data() {
    for path in [
        "../out",
        "/out",
        "C:/out",
        "a\\b",
        "NUL.txt",
        "script:ads",
        "a/./b",
    ] {
        assert!(Tree::archive(&zip(&[(path, b"x")])).is_err(), "{path}");
    }
    for entries in [
        vec![("a/x", b"x".as_slice()), ("A/y", b"y".as_slice())],
        vec![("a", b"x".as_slice()), ("a/y", b"y".as_slice())],
        vec![("a/x", b"x".as_slice()), ("a", b"y".as_slice())],
        vec![("a", b"x".as_slice()), ("A", b"y".as_slice())],
    ] {
        assert!(Tree::archive(&zip(&entries)).is_err());
    }
    let mut symlink = zip::ZipWriter::new(Cursor::new(Vec::new()));
    symlink
        .add_symlink(
            "link",
            "../outside",
            zip::write::SimpleFileOptions::default(),
        )
        .unwrap();
    assert!(Tree::archive(&symlink.finish().unwrap().into_inner())
        .unwrap_err()
        .contains("links"));
    for bytes in [
        zip(&[("normal", b"content")]),
        tar(&[("normal", b"content")]),
    ] {
        assert!(Tree::archive(&bytes[..bytes.len() / 2]).is_err());
    }
    let mut bytes = tar(&[("normal", b"content")]);
    let end = bytes.len();
    bytes[end - 8] ^= 1;
    assert!(Tree::archive(&bytes).is_err());
}

#[test]
fn package_root_selection_is_explicit_for_multi_package_archives() {
    let manifest = br#"{"name":"example"}"#;
    let bytes = zip(&[
        ("repo/one/plugin.json", manifest),
        ("repo/two/plugin.json", manifest),
    ]);
    assert!(inspect_archive(Ecosystem::Codex, &bytes, None)
        .unwrap_err()
        .contains("subdirectory"));
    let one = inspect_archive(Ecosystem::Codex, &bytes, Some("repo/one")).unwrap();
    assert_eq!(one.tree.files().len(), 1);
    let wrapped = inspect_archive(Ecosystem::Codex, &bytes, Some("one")).unwrap();
    assert_eq!(one.snapshot, wrapped.snapshot);
    assert!(inspect_archive(Ecosystem::Codex, &bytes, Some("repo/../one")).is_err());
}

#[test]
fn dsh_metadata_preserves_dependencies_and_build_scripts_without_activation() {
    let mut tree = Tree::default();
    tree.insert("package.json", Some(serde_json::to_vec(&json!({
        "name":"@example/plugin", "version":"2", "license":"MIT", "dsh":{"bundle":{"patch":"./cordis.patch.yml"},"client":{"platform":"web"}},
        "peerDependencies":{"@deepseek-ai/dsh-agent":"0.2.2-alpha.2"},
        "optionalDependencies":{"sharp":"0.35.5"},"scripts":{"install":"never-run-fixture"}
    })).unwrap())).unwrap();
    let result = inspect(Ecosystem::Dsh, tree).unwrap();
    let manifest = result.snapshot.manifest;
    assert_eq!(manifest.name, "@example/plugin");
    assert_eq!(manifest.dependencies.len(), 2);
    assert!(manifest
        .dependencies
        .iter()
        .any(|d| d.name == "sharp" && d.optional));
    assert!(manifest
        .components
        .iter()
        .any(|c| c.reason.contains("cordis.patch.yml is missing")));
    assert!(manifest
        .components
        .iter()
        .any(|c| c.kind == ComponentKind::Build && c.support == Support::Unverified));
    assert!(manifest.skills.is_empty());
}

#[test]
fn snapshot_validation_detects_changed_receipts_and_size_bombs() {
    let good = inspect(Ecosystem::Codex, base()).unwrap();
    let mut snapshot = good.snapshot.clone();
    snapshot.resources[0].bytes = dolores_core::plugin_bundles::MAX_FILE_BYTES + 1;
    assert!(snapshot.validate().is_err());
    let mut snapshot = good.snapshot;
    snapshot.directories.retain(|p| p != "skills");
    assert!(snapshot.validate().is_err());
    let mut tree = Tree::default();
    let block = vec![b'x'; dolores_core::plugin_bundles::MAX_FILE_BYTES + 1];
    assert!(tree.insert("big", Some(block)).is_err());
    assert!(tree.files().is_empty());
}

#[test]
#[ignore = "Explicit public corpus path; downloads never run in ordinary tests"]
fn pinned_public_distributions_are_inspected_without_executing_them() {
    let root = std::path::PathBuf::from(
        std::env::var_os("DOLORES_PLUGIN_CORPUS")
            .expect("Set DOLORES_PLUGIN_CORPUS to the explicitly downloaded public distributions"),
    );
    for (name, ecosystem, digest, expected) in [
        (
            "superpowers.zip",
            Ecosystem::Codex,
            "e82e5293d5609dd5214c2f0cadd9aab6cc059800b245865a2c892b252a5beee3",
            "superpowers",
        ),
        (
            "build-web-apps.zip",
            Ecosystem::Codex,
            "d83cf7cb30357d11a6b4bb0bfb8f69dfd08b7f7b16c91aa5c69dad25d9d1112a",
            "build-web-apps",
        ),
        (
            "dsh-im.tgz",
            Ecosystem::Dsh,
            "8f643189c1251df6688111db746acb9946f753069c66f86f1e1bc04eb3024061",
            "@xmanrui/dsh-im",
        ),
        (
            "dsh-genui.tgz",
            Ecosystem::Dsh,
            "e4d09a92ba4df2c6504f0fc846f011b09a8b7d86a300ae227dc04e502945f770",
            "@changfenhuang/dsh-genui",
        ),
        (
            "ds-bot.tgz",
            Ecosystem::Dsh,
            "0cd9d4fd724a87b27f1701d5d277d11cf6acbc25a5ee99d4cc16817543f5eeec",
            "ds-bot",
        ),
    ] {
        let bytes = std::fs::read(root.join(name)).unwrap();
        assert_eq!(format!("{:x}", Sha256::digest(&bytes)), digest);
        let inspected =
            inspect_archive(ecosystem, &bytes, None).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(inspected.snapshot.manifest.name, expected);
        if expected == "superpowers" {
            assert_eq!(inspected.snapshot.manifest.skills.len(), 15);
            assert_eq!(
                inspected.snapshot.manifest.components[0].support,
                Support::Empty
            );
        }
        if expected == "build-web-apps" {
            assert!(!inspected.snapshot.manifest.skills.is_empty());
        }
        eprintln!(
            "{name}: {} files, {} skills, digest {}",
            inspected.tree.files().len(),
            inspected.snapshot.manifest.skills.len(),
            inspected.snapshot.digest
        );
    }
}

#[test]
fn cache_publication_is_immutable_and_changed_or_unknown_resources_survive_removal() {
    let profile = tempfile::tempdir().unwrap();
    let cache = cache::Cache::open(profile.path()).unwrap();
    let inspected = inspect(Ecosystem::Codex, base()).unwrap();
    let path = cache.publish(&inspected).unwrap();
    cache.verify(&inspected.snapshot).unwrap();
    assert_eq!(cache.publish(&inspected).unwrap(), path);
    assert_eq!(
        cache
            .resource(&inspected.snapshot, "skills/first/SKILL.md")
            .unwrap(),
        skill("first").as_bytes()
    );
    let original = std::fs::read(path.join("shared/check.md")).unwrap();
    std::fs::write(
        path.join("shared/check.md"),
        "Keep these changed user bytes",
    )
    .unwrap();
    assert!(cache
        .resource(&inspected.snapshot, "shared/check.md")
        .is_err());
    assert!(cache.publish(&inspected).is_err());
    assert!(cache.remove_unreferenced(&inspected.snapshot).is_err());
    assert_eq!(
        std::fs::read_to_string(path.join("shared/check.md")).unwrap(),
        "Keep these changed user bytes"
    );
    std::fs::write(path.join("shared/check.md"), original).unwrap();
    std::fs::create_dir(path.join(".git")).unwrap();
    std::fs::write(path.join(".git/keep"), "Unknown user data").unwrap();
    assert!(cache.verify(&inspected.snapshot).is_err());
    assert!(cache.remove_unreferenced(&inspected.snapshot).is_err());
    std::fs::remove_file(path.join(".git/keep")).unwrap();
    std::fs::remove_dir(path.join(".git")).unwrap();
    cache.remove_unreferenced(&inspected.snapshot).unwrap();
    assert!(!path.exists());
}

#[test]
fn retained_archive_and_partial_staging_never_replace_valid_content() {
    let profile = tempfile::tempdir().unwrap();
    let cache = cache::Cache::open(profile.path()).unwrap();
    let tree = base();
    let files: Vec<_> = tree
        .files()
        .iter()
        .map(|(p, b)| (p.as_str(), b.as_slice()))
        .collect();
    let bytes = zip(&files);
    let archive_id = cache.retain_archive(&bytes).unwrap();
    assert_eq!(cache.archive(&archive_id).unwrap(), bytes);
    assert_eq!(cache.retain_archive(&bytes).unwrap(), archive_id);
    let stage = profile
        .path()
        .join("plugin-bundles/staging/stage-public-fixture");
    std::fs::create_dir(&stage).unwrap();
    std::fs::write(
        stage.join("interrupted.txt"),
        "Incomplete download retained",
    )
    .unwrap();
    let inspected = inspect(Ecosystem::Codex, tree).unwrap();
    cache.publish(&inspected).unwrap();
    assert_eq!(cache.retained_stages().unwrap(), ["stage-public-fixture"]);
    let archive_path = profile
        .path()
        .join("plugin-bundles/archives")
        .join(&archive_id);
    std::fs::write(&archive_path, b"Changed archive bytes").unwrap();
    assert!(cache.archive(&archive_id).is_err());
    assert!(cache.retain_archive(&bytes).is_err());
    assert_eq!(
        std::fs::read(&archive_path).unwrap(),
        b"Changed archive bytes"
    );
    cache.verify(&inspected.snapshot).unwrap();
}

#[test]
fn recovery_removal_rechecks_reviewed_bytes_and_never_follows_redirected_paths() {
    let profile = tempfile::tempdir().unwrap();
    let cache = cache::Cache::open(profile.path()).unwrap();
    let stage = format!("download-{}", uuid::Uuid::new_v4());
    let path = profile.path().join("plugin-bundles/staging").join(&stage);
    std::fs::create_dir_all(path.join("payload/empty")).unwrap();
    std::fs::write(path.join("source.part"), b"Retained incomplete bytes").unwrap();
    let review = cache.review_stage(&stage).unwrap();
    std::fs::write(path.join("source.part"), b"User changed these bytes").unwrap();
    assert!(cache
        .remove_stage(&review)
        .unwrap_err()
        .contains("changed after inspection"));
    assert_eq!(
        std::fs::read(path.join("source.part")).unwrap(),
        b"User changed these bytes"
    );
    let fresh = cache.review_stage(&stage).unwrap();
    cache.remove_stage(&fresh).unwrap();
    assert!(!path.exists());
    assert!(cache.review_stage("../content").is_err());
    assert!(cache.remove_stage(&fresh).is_err());
}
