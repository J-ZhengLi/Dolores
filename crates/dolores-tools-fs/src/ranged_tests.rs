use super::*;
fn call(name: &str, value: serde_json::Value, id: &str) -> ToolCall {
    ToolCall {
        id: id.into(),
        name: name.into(),
        arguments: value.to_string(),
    }
}

#[tokio::test]
async fn large_write_snapshots_chain_edits_and_reject_external_changes() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("source.py");
    let tools = folder_tools(root.path()).unwrap();
    let (edit, create) = (&tools[3], &tools[4]);
    let prefix = "# preserved 世界\r\n".repeat(1000);
    let content = format!("{prefix}answer = 1\r\n");
    let request = create
        .prepare(&call(
            "create_text_file",
            json!({"path":"source.py","content":content}),
            "create",
        ))
        .unwrap();
    let mut receipt = create
        .invoke(&request, CancellationToken::new())
        .await
        .unwrap();
    for n in 1..=3 {
        let result: serde_json::Value = serde_json::from_str(&receipt).unwrap();
        let published = format!("{prefix}answer = {n}\r\n");
        assert_eq!(std::fs::read(&path).unwrap(), published.as_bytes());
        assert_eq!(result["snapshot"], ranged::digest(&published));
        assert!(receipt.contains("expected_snapshot"));
        assert!(!receipt.contains("preserved"));
        let mut args = json!({
            "path":"source.py",
            "old_text":format!("answer = {n}\n"),
            "new_text":format!("answer = {}\n", n + 1),
        });
        let missing = edit
            .prepare(&call("edit_text_file", args.clone(), "missing"))
            .unwrap_err();
        assert!(missing.contains("expected_snapshot"));
        assert!(missing.contains("latest successful write"));
        args["expected_snapshot"] = result["snapshot"].clone();
        let proposal = call("edit_text_file", args, &format!("edit-{n}"));
        if n == 3 {
            let external = format!("{published}# concurrent\r\n");
            std::fs::write(&path, &external).unwrap();
            assert!(edit
                .prepare(&proposal)
                .unwrap_err()
                .contains("Snapshot changed"));
            assert_eq!(std::fs::read_to_string(&path).unwrap(), external);
        } else {
            let request = edit.prepare(&proposal).unwrap();
            receipt = edit
                .invoke(&request, CancellationToken::new())
                .await
                .unwrap();
        }
    }
}

#[tokio::test]
async fn snapshot_span_removes_a_cross_page_duplicate_with_complete_review() {
    let root = tempfile::tempdir().unwrap();
    let file = root.path().join("game.js");
    let body = "  drawSprite(sprite, position, rotation); // preserved 世界\r\n".repeat(300);
    let before = format!("{body}// duplicate start\r\n{body}// duplicate end\r\nkeep();\r\n");
    let after = format!("{body}keep();\r\n");
    std::fs::write(&file, &before).unwrap();
    let tools = folder_tools(root.path()).unwrap();
    let (read, edit) = (&tools[0], &tools[3]);
    let page = read
        .prepare(&call(
            "read_text_file",
            json!({"path":"game.js","start_line":301,"line_count":1}),
            "read",
        ))
        .unwrap();
    let result: serde_json::Value =
        serde_json::from_str(&read.invoke(&page, CancellationToken::new()).await.unwrap()).unwrap();
    let proposal = call(
        "edit_text_file",
        json!({"path":"game.js","old_text":"// duplicate start\n","through_text":"// duplicate end\n",
            "new_text":"","expected_snapshot":result["snapshot"]}),
        "span",
    );
    let request = edit.prepare(&proposal).unwrap();
    assert_eq!(
        request.diff.as_deref(),
        Some(change_diff(&before, &after).as_str())
    );
    assert_eq!(
        request
            .diff
            .as_ref()
            .unwrap()
            .matches("-  drawSprite")
            .count(),
        300
    );
    assert_eq!(std::fs::read_to_string(&file).unwrap(), before);
    let external = format!("{before}// external update\r\n");
    std::fs::write(&file, &external).unwrap();
    assert!(edit
        .invoke(&request, CancellationToken::new())
        .await
        .unwrap_err()
        .contains("changed"));
    assert!(edit
        .prepare(&proposal)
        .unwrap_err()
        .contains("Snapshot changed"));
    assert_eq!(std::fs::read_to_string(&file).unwrap(), external);
    std::fs::write(&file, &before).unwrap();
    let request = edit.prepare(&proposal).unwrap();
    let receipt: serde_json::Value = serde_json::from_str(
        &edit
            .invoke(&request, CancellationToken::new())
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(receipt["snapshot"], ranged::digest(&after));
    assert_eq!(std::fs::read_to_string(&file).unwrap(), after);
}

#[tokio::test]
async fn small_span_requires_a_snapshot_and_never_falls_back_to_one_match() {
    let root = tempfile::tempdir().unwrap();
    let file = root.path().join("note");
    let source = "head\r\nstart\r\nbody\r\nend\r\ntail";
    std::fs::write(&file, source).unwrap();
    let tools = folder_tools(root.path()).unwrap();
    let (read, edit) = (&tools[0], &tools[3]);
    let prepare = |args| edit.prepare(&call("edit_text_file", args, "span"));
    let mut args =
        json!({"path":"note","old_text":"start\n","through_text":"end\n","new_text":"start\n"});
    assert_eq!(
        prepare(args.clone()).unwrap_err(),
        dolores_core::MISSING_SPAN_SNAPSHOT
    );
    let page = read
        .prepare(&call(
            "read_text_file",
            json!({"path":"note","start_line":1}),
            "read",
        ))
        .unwrap();
    let result: serde_json::Value =
        serde_json::from_str(&read.invoke(&page, CancellationToken::new()).await.unwrap()).unwrap();
    args["expected_snapshot"] = result["snapshot"].clone();
    let mut invalid = args.clone();
    invalid["new_text"] = json!("start\nbody\nend\n");
    assert_eq!(
        prepare(invalid.clone()).unwrap_err(),
        dolores_core::UNCHANGED_SPAN
    );
    invalid["through_text"] = serde_json::Value::Null;
    assert_eq!(prepare(invalid).unwrap_err(), "Invalid edit arguments.");
    // Replacing the span with its opening text still removes the body and end.
    let request = prepare(args).unwrap();
    edit.invoke(&request, CancellationToken::new())
        .await
        .unwrap();
    assert_eq!(
        std::fs::read_to_string(file).unwrap(),
        "head\r\nstart\r\ntail"
    );
}

#[test]
fn spans_require_globally_unique_ordered_boundaries_and_a_bounded_diff() {
    let root = tempfile::tempdir().unwrap();
    let file = root.path().join("note");
    let tools = folder_tools(root.path()).unwrap();
    let reject = |source: &str, old: &str, end: &str| {
        std::fs::write(&file, source).unwrap();
        let proposal = call(
            "edit_text_file",
            json!({"path":"note","old_text":old,"through_text":end,"new_text":"",
                "expected_snapshot":ranged::digest(source)}),
            "span",
        );
        let error = tools[3].prepare(&proposal).unwrap_err();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), source);
        error
    };
    for (source, old, end) in [
        ("start end", "start", ""),
        ("start end", "start", "END"),
        ("end start", "start", "end"),
        ("start", "start", "start"),
        ("abc", "ab", "bc"),
        ("end start end", "start", "end"),
        ("start 界界界", "start", "界界"),
        ("start\r\nend\r\nend\r\n", "start\n", "end\n"),
        ("start\nbody\r\nend\r\n", "start\n", "end\n"),
    ] {
        assert_eq!(reject(source, old, end), dolores_core::INVALID_SPAN_END);
    }
    assert!(reject("界界界 end", "界界", "end").contains("more than once"));
    assert!(reject("start end start", "start", "end").contains("more than once"));
    assert!(reject("start end", "", "end").contains("nonempty"));
    let large = format!(
        "start{}end",
        "x".repeat(dolores_core::MAX_FILE_REVIEW_BYTES)
    );
    assert!(reject(&large, "start", "end").contains("review allocation"));
}

#[tokio::test]
async fn large_unicode_crlf_snapshot_edit_and_conflict_refresh_preserve_other_lines() {
    let dir = tempfile::tempdir().unwrap();
    let prefix = "# 世界 preserved\r\n".repeat(1600);
    let text = format!("{prefix}answer = 41\r\n");
    std::fs::write(dir.path().join("large.py"), &text).unwrap();
    let tools = folder_tools(dir.path()).unwrap();
    let read = &tools[0];
    let edit = &tools[3];
    let r = read
        .prepare(&call(
            "read_text_file",
            json!({"path":"large.py","start_line":1601,"line_count":1}),
            "read",
        ))
        .unwrap();
    let value: serde_json::Value =
        serde_json::from_str(&read.invoke(&r, CancellationToken::new()).await.unwrap()).unwrap();
    assert_eq!(value["text"], "answer = 41\r\n");
    let arguments = json!({"path":"large.py","old_text":"answer = 41\n","new_text":"answer = 42\n","expected_snapshot":value["snapshot"]});
    let p = edit
        .prepare(&call("edit_text_file", arguments.clone(), "edit"))
        .unwrap();
    std::fs::write(
        dir.path().join("large.py"),
        format!("{text}# concurrent\r\n"),
    )
    .unwrap();
    assert!(edit
        .invoke(&p, CancellationToken::new())
        .await
        .unwrap_err()
        .contains("changed"));
    assert!(edit
        .prepare(&call("edit_text_file", arguments, "stale"))
        .unwrap_err()
        .contains("Snapshot changed"));
    let fresh: serde_json::Value =
        serde_json::from_str(&read.invoke(&r, CancellationToken::new()).await.unwrap()).unwrap();
    let p=edit.prepare(&call("edit_text_file",json!({"path":"large.py","old_text":"answer = 41\n","new_text":"answer = 42\n","expected_snapshot":fresh["snapshot"]}),"fresh")).unwrap();
    edit.invoke(&p, CancellationToken::new()).await.unwrap();
    assert_eq!(
        std::fs::read_to_string(dir.path().join("large.py")).unwrap(),
        format!("{prefix}answer = 42\r\n# concurrent\r\n")
    );
}
#[test]
fn invalid_ranges_fail_and_long_unicode_lines_are_exactly_retrievable() {
    assert!(ranged::range(Some(0), Some(1)).is_err());
    assert!(ranged::range(Some(1), Some(121)).is_err());
    let original = "世界\\\"".repeat(16000);
    let mut reconstructed = String::new();
    let mut range = None;
    loop {
        let page: serde_json::Value =
            serde_json::from_str(&ranged::render(&original, range.as_deref()).unwrap()).unwrap();
        assert!(page.to_string().len() <= MAX_TOOL_BYTES);
        reconstructed.push_str(page["text"].as_str().unwrap());
        if page["hasMore"] == false {
            break;
        }
        range = Some(
            ranged::byte_range(
                Some(page["nextByte"].as_u64().unwrap() as usize),
                Some(65536),
            )
            .unwrap(),
        );
    }
    assert_eq!(reconstructed, original);
    assert!(ranged::render(&original, Some("bytes:1:4096")).is_err());
}
#[tokio::test]
async fn multi_megabyte_source_is_read_without_loading_an_entire_snapshot() {
    use sha2::{Digest, Sha256};
    let root = tempfile::tempdir().unwrap();
    let text = format!("{}\npublic final 世界", "界".repeat(600000));
    std::fs::write(root.path().join("large.txt"), &text).unwrap();
    let read = ReadTextFile::new(root.path()).unwrap();
    let request = read
        .prepare(&call(
            "read_text_file",
            json!({"path":"large.txt","start_line":2,"line_count":1}),
            "large",
        ))
        .unwrap();
    let value: serde_json::Value = serde_json::from_str(
        &read
            .invoke(&request, CancellationToken::new())
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(value["text"], "public final 世界");
    assert_eq!(
        value["snapshot"],
        format!("{:x}", Sha256::digest(text.as_bytes()))
    );
    assert_eq!(value["hasMore"], false);
    let request = read
        .prepare(&call(
            "read_text_file",
            json!({"path":"large.txt","start_byte":65535,"max_bytes":8192}),
            "offset",
        ))
        .unwrap();
    let value: serde_json::Value = serde_json::from_str(
        &read
            .invoke(&request, CancellationToken::new())
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(value["startByte"], 65535);
    assert_eq!(
        value["text"].as_str().unwrap(),
        &text[65535..value["nextByte"].as_u64().unwrap() as usize]
    );
    let request = read
        .prepare(&call(
            "read_text_file",
            json!({"path":"large.txt","start_byte":0,"max_bytes":1}),
            "one-codepoint",
        ))
        .unwrap();
    let first: serde_json::Value = serde_json::from_str(
        &read
            .invoke(&request, CancellationToken::new())
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(first["text"], "界");
    assert_eq!(first["nextByte"], 3);
    assert_eq!(first["hasMore"], true);
}
