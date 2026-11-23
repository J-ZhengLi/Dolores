use super::Tree;
use dolores_core::plugin_bundles::*;
use serde_json::{json, Value};

fn json_file(tree: &Tree, path: &str) -> Result<Value, String> {
    let bytes = tree
        .get(path)
        .ok_or_else(|| format!("Plugin is missing {path}."))?;
    if bytes.len() > MAX_MANIFEST_BYTES {
        return Err(format!("Plugin metadata {path} exceeds 256 KiB."));
    }
    let value: Value = serde_json::from_slice(bytes)
        .map_err(|_| format!("Plugin metadata {path} is invalid JSON."))?;
    if !value.is_object() {
        return Err(format!("Plugin metadata {path} must be a JSON object."));
    }
    Ok(value)
}

fn field(value: &Value, name: &str, default: &str) -> Result<String, String> {
    value
        .get(name)
        .map(|v| {
            v.as_str()
                .map(str::to_owned)
                .ok_or_else(|| format!("Plugin {name} must be text."))
        })
        .unwrap_or_else(|| Ok(default.to_owned()))
}

fn path(value: &str) -> Result<String, String> {
    let path = value
        .strip_prefix("./")
        .ok_or("Manifest paths must start with ./ and stay inside the plugin root.")?;
    let path = path.strip_suffix('/').unwrap_or(path);
    dolores_core::skill_packages::validate_path(path)?;
    Ok(path.to_owned())
}

pub(super) fn parse(ecosystem: Ecosystem, tree: &Tree) -> Result<Manifest, String> {
    match ecosystem {
        Ecosystem::Codex => codex(tree),
        Ecosystem::Dsh => dsh(tree),
    }
}

fn base(ecosystem: Ecosystem, format: &str, path: &str, value: &Value) -> Result<Manifest, String> {
    Ok(Manifest {
        schema: 1,
        ecosystem,
        format: format.into(),
        path: path.into(),
        overlay: None,
        name: field(value, "name", "")?,
        version: field(value, "version", "unversioned")?,
        description: field(value, "description", "")?,
        license: value
            .get("license")
            .map(|_| field(value, "license", ""))
            .transpose()?,
        skills: vec![],
        onboarding_skill: None,
        components: vec![],
        dependencies: vec![],
        metadata: value.clone(),
    })
}

fn codex(tree: &Tree) -> Result<Manifest, String> {
    let portable = tree.get("plugin.json").is_some();
    let manifest_path = if portable {
        "plugin.json"
    } else {
        ".codex-plugin/plugin.json"
    };
    let root = json_file(tree, manifest_path)?;
    let mut manifest = base(
        Ecosystem::Codex,
        if portable {
            "codex-portable-2026-10"
        } else {
            "codex-legacy-fallback-2026-10"
        },
        manifest_path,
        &root,
    )?;
    // An inline object replaces the whole overlay; even {} prevents merging.
    // Invalid/unreadable unused legacy files cannot override a portable package.
    let inline = root.get("extensions").and_then(|v| v.get("com.openai"));
    if inline.is_some_and(|v| !v.is_object()) {
        return Err("extensions.com.openai must be an object when present.".into());
    }
    let settings = if portable {
        if let Some(inline) = inline {
            manifest.overlay = Some("plugin.json".into());
            inline.clone()
        } else if tree.get(".codex-plugin/plugin.json").is_some() {
            manifest.overlay = Some(".codex-plugin/plugin.json".into());
            json_file(tree, ".codex-plugin/plugin.json")?
        } else {
            json!({})
        }
    } else {
        manifest.overlay = Some(manifest_path.into());
        root.clone()
    };
    manifest.metadata = json!({"identity":root,"openai":settings});
    let skill_roots = if portable {
        None
    } else {
        settings.get("skills")
    };
    if let Some(declared) = skill_roots {
        for selected in string_paths(declared)? {
            read_skills(tree, &selected, true, &mut manifest)?;
        }
    } else {
        read_skills(tree, "skills", false, &mut manifest)?;
    }
    let onboarding = if portable {
        settings.get("onboardingSkill")
    } else {
        settings
            .get("extensions")
            .and_then(|v| v.get("com.openai"))
            .and_then(|v| v.get("onboardingSkill"))
            .or_else(|| settings.get("onboardingSkill"))
    };
    if let Some(value) = onboarding {
        manifest.onboarding_skill = Some(path(
            value
                .as_str()
                .ok_or("Onboarding skill must be a relative path.")?,
        )?);
    }
    let hooks = settings.get("hooks").cloned().or_else(|| {
        tree.get("hooks/hooks.json")
            .map(|_| json!("./hooks/hooks.json"))
    });
    if let Some(declaration) = hooks {
        manifest.components.push(component(tree, ComponentKind::Hooks, "hooks", declaration,
            "Plugin hooks have no approved bundle runtime. Review their commands before enabling an adapter.")?);
    }
    // Root mcp.json is canonical when present. A legacy declaration remains a
    // fallback, never an additional server catalog merged into the root catalog.
    let mcp = if tree.get("mcp.json").is_some() {
        Some(json!("./mcp.json"))
    } else {
        settings
            .get("mcpServers")
            .cloned()
            .or_else(|| tree.get(".mcp.json").map(|_| json!("./.mcp.json")))
    };
    if let Some(declaration) = mcp {
        manifest.components.push(component(tree, ComponentKind::Mcp, "mcp", declaration,
            "Bundled MCP services require a connection adapter and their own authentication. Installing skills does not start them.")?);
    }
    if let Some(declaration) = settings
        .get("apps")
        .cloned()
        .or_else(|| tree.get(".app.json").map(|_| json!("./.app.json")))
    {
        manifest.components.push(component(tree, ComponentKind::Apps, "apps", declaration,
            "This plugin declares host apps. Dolores cannot provide Codex account or desktop app services from their IDs.")?);
    }
    Ok(manifest)
}

fn string_paths(value: &Value) -> Result<Vec<String>, String> {
    match value {
        Value::String(value) => Ok(vec![path(value)?]),
        Value::Array(values) if values.len() <= MAX_COMPONENTS => values
            .iter()
            .map(|v| path(v.as_str().ok_or("Plugin skill paths must be strings.")?))
            .collect(),
        _ => Err("Plugin skill paths must be a path or an array of paths.".into()),
    }
}

fn read_skills(
    tree: &Tree,
    selected: &str,
    required: bool,
    manifest: &mut Manifest,
) -> Result<(), String> {
    let direct = if selected.ends_with("/SKILL.md") {
        Some(selected.to_owned())
    } else if tree.get(&format!("{selected}/SKILL.md")).is_some() {
        Some(format!("{selected}/SKILL.md"))
    } else {
        None
    };
    let mut paths = Vec::new();
    if let Some(direct) = direct {
        paths.push(direct);
    } else {
        let prefix = format!("{selected}/");
        for candidate in tree.files().keys() {
            if let Some(rest) = candidate.strip_prefix(&prefix) {
                if rest
                    .split_once('/')
                    .is_some_and(|(name, rest)| !name.is_empty() && rest == "SKILL.md")
                {
                    paths.push(candidate.clone());
                }
            }
        }
    }
    if required && paths.is_empty() && !tree.has_directory(selected) {
        manifest.components.push(Component { kind: ComponentKind::Skills, name: selected.into(), paths: vec![selected.into()],
            declaration: json!(selected), support: Support::Unavailable, reason: format!("Declared skills directory {selected} is missing. Choose a complete package distribution.") });
    }
    for path in paths {
        let bytes = tree.get(&path).ok_or("Declared SKILL.md is missing.")?;
        if bytes.len() > dolores_core::MAX_SKILL_BYTES {
            return Err(format!("Plugin skill {path} exceeds 1 MiB."));
        }
        let text = std::str::from_utf8(bytes)
            .map_err(|_| format!("Plugin skill {path} must be UTF-8."))?;
        let document = dolores_tools_fs::parse_bundled_skill_document(text.into())
            .map_err(|e| format!("{path}: {e}"))?;
        manifest.skills.push(Skill {
            name: document.name,
            description: document.description,
            path,
        });
    }
    Ok(())
}

fn component(
    tree: &Tree,
    kind: ComponentKind,
    name: &str,
    declaration: Value,
    reason: &str,
) -> Result<Component, String> {
    let mut paths = Vec::new();
    let mut missing = Vec::new();
    let mut empty = true;
    let values: Vec<_> = match &declaration {
        Value::Array(values) if values.len() <= MAX_COMPONENTS => values.iter().collect(),
        Value::Array(_) => return Err("Plugin component declares too many entries.".into()),
        value => vec![value],
    };
    for value in values {
        let value = if let Some(reference) = value.as_str() {
            let path = path(reference)?;
            let parsed = if tree.get(&path).is_some() {
                Some(json_file(tree, &path)?)
            } else {
                missing.push(path.clone());
                None
            };
            paths.push(path);
            parsed
        } else if value.is_object() {
            Some(value.clone())
        } else {
            return Err(
                "Plugin component must be an object, relative JSON path, or array of these.".into(),
            );
        };
        if let Some(value) = value {
            // Wrapped empty catalogs are explicitly empty too.
            let content = match kind {
                ComponentKind::Mcp => value.get("mcpServers").unwrap_or(&value),
                ComponentKind::Apps => value.get("apps").unwrap_or(&value),
                ComponentKind::Hooks => value.get("hooks").unwrap_or(&value),
                _ => &value,
            };
            empty &= content.as_object().is_some_and(|o| o.is_empty());
        }
    }
    let support = if empty && missing.is_empty() {
        Support::Empty
    } else {
        Support::Unavailable
    };
    Ok(Component {
        kind,
        name: name.into(),
        paths,
        declaration,
        support,
        reason: if !missing.is_empty() {
            format!(
                "Missing plugin configuration: {}. Choose a complete distribution.",
                missing.join(", ")
            )
        } else if support == Support::Empty {
            String::new()
        } else {
            reason.into()
        },
    })
}

pub(crate) const DSH_ENTRYPOINT: &str = "dsh-entrypoint";

fn js_entry_paths(tree: &Tree, manifest: &Value) -> Vec<String> {
    fn visit(value: &Value, found: &mut Vec<String>) {
        match value {
            Value::String(entry) => {
                if let Ok(entry) = path(entry) {
                    found.push(entry);
                }
            }
            Value::Array(entries) => entries.iter().for_each(|entry| visit(entry, found)),
            Value::Object(entries) => entries.values().for_each(|entry| visit(entry, found)),
            _ => {}
        }
    }
    let mut candidates = Vec::new();
    if let Some(exports) = manifest.get("exports").filter(|value| !value.is_null()) {
        if let Some(entry) = exports.get(".") {
            visit(entry, &mut candidates);
        } else if !exports
            .as_object()
            .is_some_and(|keys| keys.keys().any(|key| key.starts_with('.')))
        {
            visit(exports, &mut candidates);
        }
    } else {
        if let Some(main) = manifest["main"].as_str() {
            let main = main.strip_prefix("./").unwrap_or(main);
            candidates.extend([
                main.into(),
                format!("{main}.js"),
                format!("{main}/index.js"),
            ]);
        }
        candidates.push("index.js".into());
    }
    candidates.retain(|entry| {
        [".js", ".mjs", ".cjs"]
            .iter()
            .any(|suffix| entry.ends_with(suffix))
            && dolores_core::skill_packages::validate_path(entry).is_ok()
            && tree.get(entry).is_some()
    });
    candidates.sort_unstable();
    candidates.dedup();
    candidates
}

fn dsh(tree: &Tree) -> Result<Manifest, String> {
    let root = json_file(tree, "package.json")?;
    let mut manifest = base(Ecosystem::Dsh, "dsh-package-2026-10", "package.json", &root)?;
    if !root.get("dsh").is_some_and(Value::is_object)
        && !root
            .get("peerDependencies")
            .and_then(Value::as_object)
            .is_some_and(|p| p.keys().any(|k| k.starts_with("@deepseek-ai/")))
    {
        return Err("This package has no DSH metadata or service dependencies. Choose a DSH plugin distribution.".into());
    }
    for kind in [
        "dependencies",
        "optionalDependencies",
        "peerDependencies",
        "engines",
    ] {
        if let Some(value) = root.get(kind) {
            let dependencies = value
                .as_object()
                .ok_or_else(|| format!("Plugin {kind} must be an object."))?;
            for (name, requirement) in dependencies {
                manifest.dependencies.push(Dependency {
                    kind: kind.into(),
                    name: name.clone(),
                    requirement: requirement
                        .as_str()
                        .ok_or("Plugin dependency requirements must be strings.")?
                        .into(),
                    optional: kind == "optionalDependencies"
                        || (kind == "peerDependencies"
                            && root
                                .get("peerDependenciesMeta")
                                .and_then(|m| m.get(name))
                                .and_then(|m| m.get("optional"))
                                .and_then(Value::as_bool)
                                == Some(true)),
                });
            }
        }
    }
    let mut paths = Vec::new();
    let patch = root
        .get("dsh")
        .and_then(|v| v.get("bundle"))
        .and_then(|v| v.get("patch"));
    if let Some(patch) = patch {
        paths = match patch {
            Value::String(value) => vec![path(value)?],
            Value::Array(values) if !values.is_empty() && values.len() <= 32 => values
                .iter()
                .map(|value| {
                    path(
                        value
                            .as_str()
                            .ok_or("DSH bundle patch paths must be strings.")?,
                    )
                })
                .collect::<Result<_, String>>()?,
            _ => return Err(
                "DSH bundle patch must be one relative path or an ordered list of up to 32 paths."
                    .into(),
            ),
        };
    }
    let entry_paths = if patch.is_none() {
        js_entry_paths(tree, &root)
    } else {
        vec![]
    };
    if entry_paths.is_empty() {
        let missing = paths.iter().find(|p| tree.get(p).is_none());
        manifest.components.push(Component { kind: ComponentKind::Services, name: "dsh".into(),
            reason: missing.map(|p| format!("DSH bundle patch {p} is missing. Choose a complete package."))
                .unwrap_or_else(|| "DSH service activation requires the versioned JavaScript host. Package inspection does not execute its entrypoints.".into()),
            paths, declaration: root.get("dsh").cloned().unwrap_or_else(|| json!({})), support: Support::Unavailable });
    } else {
        manifest.components.push(Component {
            kind: ComponentKind::Services,
            name: DSH_ENTRYPOINT.into(),
            paths: entry_paths,
            declaration: root
                .get("exports")
                .or_else(|| root.get("main"))
                .cloned()
                .unwrap_or(Value::Null),
            support: Support::Unavailable,
            reason:
                "Start services to load the reviewed package root with its default configuration."
                    .into(),
        });
    }
    if let Some(client) = root.get("dsh").and_then(|v| v.get("client")) {
        manifest.components.push(Component { kind: ComponentKind::Client, name: "client".into(), paths: vec![],
            declaration: client.clone(), support: Support::Unavailable,
            reason: "This package contributes a web client. Its DSH client services and embedded UI require a rendering adapter.".into() });
    }
    if let Some(scripts) = root.get("scripts") {
        if !scripts.is_object() {
            return Err("Package scripts must be an object.".into());
        }
        if !scripts.as_object().unwrap().is_empty() {
            manifest.components.push(Component { kind: ComponentKind::Build, name: "scripts".into(), paths: vec![], declaration: scripts.clone(), support: Support::Unverified,
                reason: "Package scripts are retained for a bounded installation plan. Inspection never runs lifecycle or build scripts.".into() });
        }
    }
    Ok(manifest)
}
