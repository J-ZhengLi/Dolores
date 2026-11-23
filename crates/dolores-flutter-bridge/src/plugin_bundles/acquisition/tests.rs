use super::*;
use crate::plugin_bundles::cache::Cache;
use std::{
    io::{Cursor, Read, Write},
    net::TcpListener,
    sync::{Arc, Mutex},
};

fn archive() -> Vec<u8> {
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    zip.start_file("plugin.json", zip::write::SimpleFileOptions::default())
        .unwrap();
    zip.write_all(br#"{"name":"example","version":"1.2.3"}"#)
        .unwrap();
    zip.finish().unwrap().into_inner()
}

fn server(
    body: Vec<u8>,
    extra_length: usize,
    redirect: bool,
) -> (String, std::thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let handle = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let mut request = [0; 4096];
        let _ = stream.read(&mut request);
        if redirect {
            let _ = stream.write_all(b"HTTP/1.1 302 Found\r\nLocation: https://example.invalid/never-follow\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
        } else {
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len() + extra_length
            );
            let _ = stream.write_all(response.as_bytes());
            let _ = stream.write_all(&body);
        }
    });
    (format!("http://{address}/public.zip"), handle)
}
fn request(url: String, digest: String) -> Request {
    Request::Package {
        name: "example".into(),
        version: "1.2.3".into(),
        url,
        digest,
    }
}

#[test]
fn only_explicit_pinned_public_sources_are_accepted() {
    let revision = "a".repeat(40);
    assert_eq!(
        repository_url("https://github.com/owner/repository.git", &revision).unwrap(),
        format!("https://codeload.github.com/owner/repository/zip/{revision}")
    );
    for repository in [
        "https://user:secret@github.com/a/b",
        "https://github.com/a/b?token=x",
        "https://github.com/a/b#main",
        "https://other.invalid/a/b",
        "https://github.com/a/b/tree/main",
        "https://github.com/a/%2e%2e",
    ] {
        assert!(
            repository_url(repository, &revision).is_err(),
            "{repository}"
        );
    }
    assert!(repository_url("https://github.com/a/b", "main").is_err());
    assert!(public_url("http://127.0.0.1:1/", false).is_err());
    assert!(public_url("file:///private", false).is_err());
    assert!(verify(b"public", &"a".repeat(64)).is_err());
}

#[tokio::test]
async fn local_archive_retains_exact_bytes_and_cancellation_changes_no_installation() {
    let profile = tempfile::tempdir().unwrap();
    let bytes = archive();
    let path = profile.path().join("public.zip");
    std::fs::write(&path, &bytes).unwrap();
    let value = acquire(
        profile.path(),
        Ecosystem::Codex,
        Request::Archive {
            path: path.clone(),
            digest: None,
            subdirectory: None,
        },
        CancellationToken::new(),
        |_| {},
    )
    .await
    .unwrap();
    assert_eq!(value.archive.unwrap(), bytes);
    assert_eq!(value.inspected.snapshot.manifest.name, "example");
    value.source.validate().unwrap();
    let name = value.stage.unwrap();
    assert_eq!(
        Cache::recovery_status(profile.path(), &name).unwrap()["phase"],
        "ready"
    );
    assert!(!profile.path().join("plugin-bundles/content").exists());
    let cancel = CancellationToken::new();
    cancel.cancel();
    assert!(acquire(
        profile.path(),
        Ecosystem::Codex,
        Request::Archive {
            path,
            digest: None,
            subdirectory: None
        },
        cancel,
        |_| {}
    )
    .await
    .unwrap_err()
    .contains("canceled"));
    let directory = profile.path().join("directory");
    std::fs::create_dir(&directory).unwrap();
    std::fs::write(directory.join("plugin.json"), br#"{"name":"directory"}"#).unwrap();
    let selected = acquire(
        profile.path(),
        Ecosystem::Codex,
        Request::Directory { path: directory },
        CancellationToken::new(),
        |_| {},
    )
    .await
    .unwrap();
    assert!(selected.stage.is_none());
    assert_eq!(selected.inspected.snapshot.manifest.name, "directory");
}

#[tokio::test]
async fn exact_remote_pin_is_verified_before_inspection_and_wrong_identity_refuses() {
    let profile = tempfile::tempdir().unwrap();
    let bytes = archive();
    let digest = format!("{:x}", Sha256::digest(&bytes));
    let (url, handle) = server(bytes.clone(), 0, false);
    let result = acquire_with(
        profile.path(),
        Ecosystem::Codex,
        request(url, digest),
        CancellationToken::new(),
        |_| {},
        true,
    )
    .await
    .unwrap();
    handle.join().unwrap();
    assert_eq!(result.archive.unwrap(), bytes);
    let (url, handle) = server(bytes.clone(), 0, false);
    let error = acquire_with(
        profile.path(),
        Ecosystem::Codex,
        request(url, "0".repeat(64)),
        CancellationToken::new(),
        |_| {},
        true,
    )
    .await
    .unwrap_err();
    handle.join().unwrap();
    assert!(error.contains("digest does not match"));
    let (url, handle) = server(bytes.clone(), 0, false);
    let mut request = request(url, format!("{:x}", Sha256::digest(&bytes)));
    if let Request::Package { version, .. } = &mut request {
        *version = "9.9.9".into();
    }
    assert!(acquire_with(
        profile.path(),
        Ecosystem::Codex,
        request,
        CancellationToken::new(),
        |_| {},
        true
    )
    .await
    .unwrap_err()
    .contains("name or version"));
    handle.join().unwrap();
}

#[tokio::test]
async fn interrupted_offline_redirect_and_canceled_downloads_remain_recoverable() {
    let profile = tempfile::tempdir().unwrap();
    let bytes = archive();
    let digest = format!("{:x}", Sha256::digest(&bytes));
    let (url, handle) = server(bytes.clone(), 100, false);
    let error = acquire_with(
        profile.path(),
        Ecosystem::Codex,
        request(url, digest.clone()),
        CancellationToken::new(),
        |_| {},
        true,
    )
    .await
    .unwrap_err();
    handle.join().unwrap();
    assert!(error.contains("interrupted"));
    let stages = std::fs::read_dir(profile.path().join("plugin-bundles/staging"))
        .unwrap()
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    assert_eq!(stages.len(), 1);
    let status =
        Cache::recovery_status(profile.path(), stages[0].file_name().to_str().unwrap()).unwrap();
    assert_eq!(status["phase"], "failed");
    let (url, handle) = server(vec![], 0, true);
    assert!(acquire_with(
        profile.path(),
        Ecosystem::Codex,
        request(url, digest.clone()),
        CancellationToken::new(),
        |_| {},
        true
    )
    .await
    .unwrap_err()
    .contains("302"));
    handle.join().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    drop(listener);
    assert!(acquire_with(
        profile.path(),
        Ecosystem::Codex,
        request(format!("http://{address}/offline"), digest.clone()),
        CancellationToken::new(),
        |_| {},
        true
    )
    .await
    .unwrap_err()
    .contains("unavailable"));
    let (url, handle) = server(bytes, 0, false);
    let cancel = CancellationToken::new();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let observed = seen.clone();
    let stop = cancel.clone();
    let error = acquire_with(
        profile.path(),
        Ecosystem::Codex,
        request(url, digest),
        cancel,
        move |p| {
            if p.phase == "downloading" && p.bytes > 0 {
                stop.cancel();
            }
            observed.lock().unwrap().push(p);
        },
        true,
    )
    .await
    .unwrap_err();
    handle.join().unwrap();
    assert!(error.contains("canceled"));
    let stage = seen
        .lock()
        .unwrap()
        .iter()
        .find_map(|p| p.stage.clone())
        .unwrap();
    assert_eq!(
        Cache::recovery_status(profile.path(), &stage).unwrap()["phase"],
        "canceled"
    );
    assert!(!profile.path().join("plugin-bundles/content").exists());
}
