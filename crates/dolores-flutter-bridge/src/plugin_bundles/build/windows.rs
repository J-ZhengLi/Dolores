use super::{digest_runtime_file, matches, Plan, RUNTIME_UNAVAILABLE};
use crate::{
    plugin_bundles::{
        cache::{write_tree, Cache},
        inspect, Inspected, Tree,
    },
    skill_packages::bundles::{strict, write_new},
};
use cap_std::fs::Dir;
use dolores_core::{plugin_bundles::BuildReceipt, ToolCall, ToolPlugin};
use dolores_tools_command::{isolation::Host, RunCommand};
use serde_json::{json, Value};
use std::{fs::OpenOptions, os::windows::fs::OpenOptionsExt, path::Path, sync::Arc};
use tokio_util::sync::CancellationToken;
use windows_sys::Win32::Storage::FileSystem::FILE_SHARE_READ;

pub(in crate::plugin_bundles) async fn execute(
    profile: &Path,
    host: Arc<Host>,
    source: Inspected,
    plan: Plan,
    cancel: CancellationToken,
) -> Result<(Inspected, BuildReceipt, String), String> {
    let cache = Cache::open(profile)?;
    let (stage, root, directory) = cache.build_stage()?;
    write_receipt(&directory, "plan.json", &json!(&plan))?;
    let result = build(&root, &directory, host, source, &plan, cancel.clone()).await;
    let result = if cancel.is_cancelled() {
        Err("Build canceled. Approve another build to retry from the reviewed source.".into())
    } else {
        result
    };
    let receipt = match &result {
        Ok((output, build)) => {
            json!({"phase":"ready","digest":output.snapshot.digest,"build":build})
        }
        Err(error) if cancel.is_cancelled() => json!({"phase":"canceled","error":error}),
        Err(error) => json!({"phase":"failed","error":error}),
    };
    write_receipt(&directory, "result.json", &receipt)
        .map_err(|error| format!("{error} Review the retained attempt {stage} in Recovery."))?;
    result
        .map(|(output, build)| (output, build, stage.clone()))
        .map_err(|error| format!("{error} Review the retained attempt {stage} in Recovery."))
}

fn write_receipt(directory: &Dir, file: &str, value: &Value) -> Result<(), String> {
    let bytes = serde_json::to_vec(value).map_err(|_| "Plugin build receipt is unavailable.")?;
    write_new(directory, file, &bytes)
}

async fn build(
    root: &Path,
    directory: &Dir,
    host: Arc<Host>,
    source: Inspected,
    plan: &Plan,
    cancel: CancellationToken,
) -> Result<(Inspected, BuildReceipt), String> {
    if cancel.is_cancelled() {
        return Err(
            "Build canceled. Inspect the attempt or retry from the reviewed source.".into(),
        );
    }
    // Hold a Windows read-only sharing handle until both isolated commands
    // finish so the executable cannot be rewritten or replaced between copies.
    let runtime = OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .open(&plan.runtime)
        .map_err(|_| RUNTIME_UNAVAILABLE)?;
    if source.snapshot.digest != plan.input_digest
        || digest_runtime_file(&runtime)? != plan.runtime_digest
    {
        return Err("Build source or Node changed. Inspect the plugin source again.".into());
    }
    let payload = strict(directory, "payload", true)?;
    write_tree(&payload, &source.tree, Some(&cancel))?;
    drop(payload);
    let command = RunCommand::new(&root.join("payload"))?
        .with_isolation(host)
        .with_log_directory(root.join("logs"))?;
    let version = run(
        &command,
        plan,
        vec!["--version".into()],
        plan.runtime_check_seconds,
        cancel.clone(),
    )
    .await?;
    let version = version["stdout"]
        .as_str()
        .and_then(|text| text.trim().strip_prefix('v'))
        .filter(|text| semver::Version::parse(text).is_ok())
        .ok_or("The reviewed executable did not report a Node version. Choose a supported Node installation.")?;
    if let Some(requirement) = &plan.node_requirement {
        if !matches(requirement, version)? {
            return Err(format!("Build dependency conflict: Node {version} does not satisfy {requirement}. Install a compatible Node release, then inspect the source again."));
        }
    }
    let args = vec![
        "--preserve-symlinks".into(),
        "--preserve-symlinks-main".into(),
        format!("./{}", plan.script),
    ];
    run(&command, plan, args, plan.timeout_seconds, cancel.clone()).await?;
    if cancel.is_cancelled() {
        return Err(
            "Build canceled. Inspect the attempt or retry from the reviewed source.".into(),
        );
    }
    let payload = strict(directory, "payload", false)?;
    let mut tree = Tree::default();
    Tree::walk(&payload, "", &mut tree, false)?;
    if tree.get(&plan.output).is_none() {
        return Err(format!("Build completed without creating {}. Check the build script or use a published distribution.", plan.output));
    }
    if source
        .tree
        .files()
        .iter()
        .any(|(path, bytes)| tree.get(path) != Some(bytes.as_slice()))
        || source
            .tree
            .directories()
            .iter()
            .any(|path| !tree.has_directory(path))
    {
        return Err("Build modified reviewed source files. Choose a build that writes new output files or use a published distribution.".into());
    }
    let output = inspect(source.snapshot.manifest.ecosystem, tree)?;
    let receipt = BuildReceipt {
        input_digest: plan.input_digest.clone(),
        runtime_digest: plan.runtime_digest.clone(),
        node_version: version.into(),
        script: plan.script.clone(),
    };
    Ok((output, receipt))
}

async fn run(
    command: &RunCommand,
    plan: &Plan,
    args: Vec<String>,
    timeout_seconds: u64,
    cancel: CancellationToken,
) -> Result<Value, String> {
    if cancel.is_cancelled() {
        return Err("Build canceled before the command started.".into());
    }
    let request = command.prepare(&ToolCall {
        id: uuid::Uuid::new_v4().to_string(),
        name: "run_command".into(),
        arguments: json!({
            "program": plan.runtime, "args": args, "isolation": "isolated",
            "timeout_seconds": timeout_seconds, "capture_bytes": 4096
        })
        .to_string(),
    })?;
    let result = command.invoke(&request, cancel).await?;
    let result: Value =
        serde_json::from_str(&result).map_err(|_| "Plugin build process result is unavailable.")?;
    if result["cleanupComplete"] != true {
        return Err("Build process cleanup is incomplete. Use Retry cleanup in Commands before starting another build.".into());
    }
    if result["exitCode"] != 0 {
        let stderr = result["stderr"].as_str().unwrap_or_default().trim();
        let detail: String = stderr.chars().take(500).collect();
        return Err(format!(
            "Node build command failed ({}, exit {}). {detail}",
            result["reason"], result["exitCode"]
        ));
    }
    Ok(result)
}
