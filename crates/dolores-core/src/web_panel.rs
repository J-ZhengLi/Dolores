use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

pub const GENUI_VERSION: &str = "0.15.0";
pub const MAX_SPEC_BYTES: usize = 64 * 1024;
pub const MAX_STATE_BYTES: usize = 32 * 1024;
pub const MAX_ACTION_BYTES: usize = 4096;

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Artifact {
    pub block: u8,
    pub spec: String,
    pub digest: String,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Source {
    pub session: String,
    pub message: i64,
    pub block: u8,
    pub digest: String,
}

/// Keep the original specification bytes in the assistant message. Only closed
/// top-level dsh-ui fences are interactive; an outer code fence stays literal.
pub fn artifacts(text: &str) -> Vec<Artifact> {
    let mut results = Vec::new();
    let mut open = None;
    let mut position = 0;
    for line in text.split_inclusive('\n') {
        let start = position;
        position += line.len();
        let delimiter = line.trim_start_matches(' ');
        if line.len() - delimiter.len() > 3 {
            continue;
        }
        let Some(symbol @ (b'`' | b'~')) = delimiter.bytes().next() else {
            continue;
        };
        let count = delimiter.bytes().take_while(|b| *b == symbol).count();
        if count < 3 {
            continue;
        }
        let info = delimiter[count..].trim();
        if let Some((kind, length, body, genui)) = open {
            if kind == symbol && count >= length && info.is_empty() {
                if genui {
                    let spec = &text[body..start];
                    if spec.len() <= MAX_SPEC_BYTES {
                        results.push(Artifact {
                            block: results.len() as u8,
                            spec: spec.into(),
                            digest: format!("{:x}", Sha256::digest(spec.as_bytes())),
                        });
                        if results.len() == 8 {
                            break;
                        }
                    }
                }
                open = None;
            }
        } else if symbol != b'`' || !info.contains('`') {
            open = Some((symbol, count, position, info == "dsh-ui"));
        }
    }
    results
}

fn has_action(spec: &Value, action: &str) -> bool {
    match spec {
        Value::Object(object) => {
            object.get("action").and_then(Value::as_str) == Some(action)
                || object.values().any(|value| has_action(value, action))
        }
        Value::Array(items) => items.iter().any(|value| has_action(value, action)),
        _ => false,
    }
}

fn password_fields(spec: &Value, fields: &mut std::collections::BTreeSet<String>) {
    match spec {
        Value::Object(object) => {
            if object.get("inputType").and_then(Value::as_str) == Some("password") {
                if let Some(id) = object.get("id").and_then(Value::as_str) {
                    fields.insert(id.into());
                }
            }
            for value in object.values() {
                password_fields(value, fields);
            }
        }
        Value::Array(items) => {
            for value in items {
                password_fields(value, fields);
            }
        }
        _ => {}
    }
}

pub fn state_json(spec: &Artifact, state: &Value) -> Result<String, String> {
    fn all_values(value: &Value, check: impl Fn(&Value) -> bool) -> bool {
        value.as_object().is_some_and(|map| map.values().all(check))
    }
    let mut state = state
        .as_object()
        .filter(|map| {
            map.iter().all(|(key, value)| match key.as_str() {
                "answers" | "fields" => all_values(value, Value::is_string),
                "locked" => value.is_boolean(),
                "multiAnswers" => all_values(value, |value| {
                    value
                        .as_array()
                        .is_some_and(|items| items.iter().all(Value::is_string))
                }),
                _ => false,
            })
        })
        .ok_or("Unsupported GenUI interaction state.")?
        .clone();
    if let Some(fields) = state.get_mut("fields").and_then(Value::as_object_mut) {
        let specification = serde_json::from_str(&spec.spec)
            .map_err(|_| "The original GenUI specification is invalid.")?;
        let mut passwords = Default::default();
        password_fields(&specification, &mut passwords);
        fields.retain(|key, _| !passwords.contains(key));
    }
    let state = serde_json::to_string(&state).map_err(|_| "Invalid GenUI state.")?;
    if state.len() > MAX_STATE_BYTES {
        return Err("This GenUI interaction contains too much data to save.".into());
    }
    Ok(state)
}

pub fn action_text(
    source: &Source,
    spec: &Artifact,
    name: &str,
    payload: &Value,
) -> Result<String, String> {
    let specification = serde_json::from_str(&spec.spec)
        .map_err(|_| "The original GenUI specification is invalid.")?;
    if name.is_empty()
        || name.len() > 120
        || name.chars().any(char::is_control)
        || !has_action(&specification, name)
        || !payload.is_object()
    {
        return Err("This action is unavailable in the saved artifact.".into());
    }
    let payload = serde_json::to_string(payload).map_err(|_| "Invalid GenUI action payload.")?;
    if payload.len() > MAX_ACTION_BYTES {
        return Err("This GenUI action contains too much data.".into());
    }
    Ok(format!(
        "GenUI action from assistant reply {} (artifact {}).\nAction: {name}\nData: {payload}",
        source.message,
        source.block + 1,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn preserves_closed_specs_and_ignores_nested_or_incomplete_blocks() {
        let text = "~~~~markdown\n```dsh-ui\n{}\n```\n~~~~\n```dsh-ui\r\n{ bad JSON }\r\n```\r\n```dsh-ui\n{}";
        let result = artifacts(text);
        assert_eq!(result.len(), 1);
        assert_eq!(result[0].spec, "{ bad JSON }\r\n");
        assert_ne!(
            result[0].digest,
            artifacts("```dsh-ui\n{ bad JSON }\n```")[0].digest
        );
    }

    #[test]
    fn native_state_validation_removes_declared_passwords() {
        let list = artifacts("```dsh-ui\n{\"items\":[{\"type\":\"input\",\"inputType\":\"password\",\"id\":\"private\"}]}\n```");
        let state = json!({"fields":{"private":"fixture","label":"Keep"}});
        assert_eq!(
            state_json(&list[0], &state).unwrap(),
            r#"{"fields":{"label":"Keep"}}"#
        );
        assert!(state_json(&list[0], &json!({"other":"value"})).is_err());
    }
}
