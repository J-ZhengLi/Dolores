use super::Inspected;
use dolores_core::{plugin_bundles::Ecosystem, skill_packages::validate_path};
use serde::Serialize;
use serde_json::Value;
use std::path::Path;

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Plan {
    runtime: String,
    runtime_digest: String,
    script: String,
    output: String,
    input_digest: String,
    node_requirement: Option<String>,
    timeout_seconds: u64,
    runtime_check_seconds: u64,
}

pub(super) fn assess(source: &Inspected, executor_available: bool) -> Option<Result<Plan, String>> {
    if source.snapshot.manifest.ecosystem != Ecosystem::Dsh {
        return None;
    }
    let package = package_json(source, "package.json").ok()?;
    let output = package.get("main")?.as_str()?;
    let output = output.strip_prefix("./").unwrap_or(output);
    if source.tree.get(output).is_some()
        || [
            ".js",
            ".json",
            ".node",
            "/index.js",
            "/index.json",
            "/index.node",
        ]
        .iter()
        .any(|suffix| source.tree.get(&format!("{output}{suffix}")).is_some())
    {
        return None;
    }
    Some(plan(source, &package, output, executor_available))
}

fn plan(
    source: &Inspected,
    package: &Value,
    output: &str,
    executor_available: bool,
) -> Result<Plan, String> {
    validate_path(output)?;
    let script = package["scripts"]["build"]
        .as_str()
        .and_then(|command| {
            let mut items = command.split_ascii_whitespace();
            match (items.next(), items.next(), items.next()) {
                (Some("node"), Some(path), None) => Some(path.strip_prefix("./").unwrap_or(path)),
                _ => None,
            }
        })
        .filter(|path| {
            [".js", ".cjs", ".mjs"].iter().any(|ext| path.ends_with(ext))
                && validate_path(path).is_ok()
                && path.bytes().all(|c| c.is_ascii_alphanumeric() || b"._/-".contains(&c))
                && source.tree.get(path).is_some()
        })
        .ok_or("This source needs a build. Choose a published distribution or one that includes a direct Node build script and its dependencies.")?;
    dependencies(source, package)?;
    let node_requirement = package["engines"]["node"].as_str().map(str::to_owned);
    if let Some(requirement) = &node_requirement {
        ranges(requirement)?;
    }
    if !executor_available || !cfg!(windows) {
        return Err("Windows Node isolation is unavailable. Check Commands for isolation status or choose a published distribution.".into());
    }
    let runtime = dolores_tools_command::resolve_launcher(
        Path::new("."),
        dolores_core::CommandSpec {
            program: "node".into(),
            args: vec![],
        },
        &std::env::var_os("PATH").unwrap_or_default(),
    )?;
    let path = Path::new(&runtime.program);
    if !path
        .file_stem()
        .is_some_and(|s| s.eq_ignore_ascii_case("node"))
        || !path
            .extension()
            .is_some_and(|s| s.eq_ignore_ascii_case("exe"))
    {
        return Err("Install a direct Windows Node executable and restart Dolores before inspecting this source.".into());
    }
    Ok(Plan {
        runtime_digest: digest_runtime(path)?,
        runtime: runtime.program,
        script: script.into(),
        output: output.into(),
        input_digest: source.snapshot.digest.clone(),
        node_requirement,
        timeout_seconds: 30,
        runtime_check_seconds: 5,
    })
}

fn package_json(source: &Inspected, path: &str) -> Result<Value, String> {
    let bytes = source
        .tree
        .get(path)
        .ok_or("Package metadata is missing.")?;
    serde_json::from_slice(bytes).map_err(|_| "Package metadata is invalid.".into())
}

fn dependencies(source: &Inspected, package: &Value) -> Result<(), String> {
    for group in [
        "dependencies",
        "optionalDependencies",
        "devDependencies",
        "peerDependencies",
    ] {
        let Some(value) = package.get(group) else {
            continue;
        };
        let items = value
            .as_object()
            .ok_or("Build dependencies must be an object.")?;
        for (name, value) in items {
            if group == "dependencies" && package["optionalDependencies"].get(name).is_some() {
                continue;
            }
            let name_parts: Vec<_> = name.split('/').collect();
            let package_name = (name_parts.len() == 1 && !name.starts_with('@'))
                || (name_parts.len() == 2 && name.starts_with('@') && name_parts[0].len() > 1);
            let path = format!("node_modules/{name}/package.json");
            if !package_name || validate_path(&path).is_err() {
                return Err("Build dependency has an invalid package name.".into());
            }
            let requirement = value
                .as_str()
                .ok_or("Build dependency requirements must be strings.")?;
            let optional = group == "optionalDependencies"
                || (group == "peerDependencies"
                    && package["peerDependenciesMeta"][name]["optional"] == true);
            if optional && source.tree.get(&path).is_none() {
                continue;
            }
            let installed = package_json(source, &path).ok();
            let version = installed
                .as_ref()
                .filter(|value| value["name"].as_str() == Some(name))
                .and_then(|value| value["version"].as_str());
            if !version.is_some_and(|version| matches(requirement, version).unwrap_or(false)) {
                return Err(format!(
                    "Build dependency conflict: {name} requires {requirement}, and the source contains {}. Choose a distribution with matching bundled dependencies or a prebuilt package.",
                    version.unwrap_or("no matching package")
                ));
            }
        }
    }
    Ok(())
}

fn ranges(value: &str) -> Result<Vec<semver::VersionReq>, String> {
    value
        .split("||")
        .map(|range| {
            let clauses = range
                .split_ascii_whitespace()
                .map(|part| {
                    if part.starts_with(|c: char| c.is_ascii_digit()) {
                        format!("={part}")
                    } else {
                        part.to_owned()
                    }
                })
                .collect::<Vec<_>>();
            if clauses.is_empty() {
                return Err("Empty build dependency range.".into());
            }
            semver::VersionReq::parse(&clauses.join(",")).map_err(|_| {
                format!("Unsupported build dependency range {value}. Choose a prebuilt package.")
            })
        })
        .collect()
}

fn matches(requirement: &str, version: &str) -> Result<bool, String> {
    let version =
        semver::Version::parse(version).map_err(|_| "Invalid build dependency version.")?;
    Ok(ranges(requirement)?
        .iter()
        .any(|range| range.matches(&version)))
}

const RUNTIME_UNAVAILABLE: &str =
    "Node executable is unavailable. Inspect the plugin source again.";

fn digest_runtime(path: &Path) -> Result<String, String> {
    let file = std::fs::File::open(path).map_err(|_| RUNTIME_UNAVAILABLE)?;
    digest_runtime_file(&file)
}

fn digest_runtime_file(file: &std::fs::File) -> Result<String, String> {
    use sha2::{Digest, Sha256};
    use std::io::Read;
    let changed = |_| RUNTIME_UNAVAILABLE;
    const MAX_RUNTIME_BYTES: u64 = 256 * 1024 * 1024;
    if !file.metadata().map_err(changed)?.is_file() {
        return Err("Build runtime must be a regular Node executable.".into());
    }
    let mut source = file.take(MAX_RUNTIME_BYTES + 1);
    let mut digest = Sha256::new();
    let bytes = std::io::copy(&mut source, &mut digest).map_err(changed)?;
    if bytes > MAX_RUNTIME_BYTES || bytes == 0 {
        return Err("Node executable exceeds the 256 MiB review limit or is empty.".into());
    }
    Ok(format!("{:x}", digest.finalize()))
}

#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub(super) use windows::execute;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plugin_bundles::{inspect, Tree};

    fn source(version: Option<&str>) -> Inspected {
        let mut tree = Tree::default();
        tree.insert(
            "package.json",
            Some(br#"{"name":"example","version":"1.0.0","main":"lib/index.js","dsh":{},"scripts":{"build":"node ./build.mjs"},"dependencies":{"example-dep":"^1.2.0"},"peerDependencies":{"optional-dep":"*"},"peerDependenciesMeta":{"optional-dep":{"optional":true}}}"#.to_vec()),
        ).unwrap();
        tree.insert("build.mjs", Some(vec![])).unwrap();
        if let Some(version) = version {
            tree.insert(
                "node_modules/example-dep/package.json",
                Some(
                    serde_json::to_vec(
                        &serde_json::json!({"name":"example-dep","version":version}),
                    )
                    .unwrap(),
                ),
            )
            .unwrap();
        }
        inspect(Ecosystem::Dsh, tree).unwrap()
    }

    #[test]
    fn build_checks_vendored_dependencies_and_respects_optional_peers() {
        for version in [None, Some("2.0.0")] {
            let Some(Err(error)) = assess(&source(version), false) else {
                panic!("Dependency conflict was accepted.");
            };
            assert!(error.contains("example-dep requires ^1.2.0"), "{error}");
        }
        let Some(Err(error)) = assess(&source(Some("1.3.0")), false) else {
            panic!("Expected isolation to be unavailable.");
        };
        assert!(error.contains("isolation"), "{error}");
    }

    #[test]
    fn build_ranges_distinguish_exact_compatible_and_unsupported_shapes() {
        assert!(!matches("1.2.3", "1.3.0").unwrap());
        assert!(matches("^22.19.0 || >=24.0.0 <25", "24.22.1").unwrap());
        assert!(!matches("^22.19.0 || >=24.0.0 <25", "25.0.0").unwrap());
        assert!(matches("workspace:*", "1.0.0").is_err());
    }
}
