//! Workflow recording export + replay core (ticket #24).
//!
//! Converts a bridge `/recording/export` trace into (a) a native blackbox scenario
//! (DSL JSON) and (b) a TypeScript codemode script that drives the 6 frozen MCP
//! tools. Also hosts the deterministic replay runner used by the `replay` CLI
//! command and by the L2 record/replay acceptance test.

use crate::client_http::HttpBridgeClient;
use crate::scenario::{Assertion, Scenario, Step};
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::Path;

/// Serializes a `Scenario` to a flat, versionable Maestro-style YAML flow
/// (`schema_version: 1`, `name`, `kind`, `steps`) without external YAML crates.
pub fn export_scenario_to_yaml(scenario: &Scenario) -> String {
    let mut out = String::new();
    out.push_str(&format!("schema_version: {}\n", scenario.schema_version));
    out.push_str(&format!(
        "name: {}\n",
        serde_json::to_string(&scenario.name).unwrap_or_else(|_| "\"\"".to_string())
    ));
    out.push_str(&format!(
        "kind: {}\n",
        serde_json::to_string(&scenario.kind).unwrap_or_else(|_| "\"scenario\"".to_string())
    ));
    if let Some(ref desc) = scenario.description {
        out.push_str(&format!(
            "description: {}\n",
            serde_json::to_string(desc).unwrap_or_else(|_| "\"\"".to_string())
        ));
    }
    out.push_str("steps:\n");
    for step in &scenario.steps {
        out.push_str(&format!(
            "  - action: {}\n",
            serde_json::to_string(&step.action).unwrap_or_else(|_| "\"\"".to_string())
        ));
        if let Some(ref expect) = step.expect {
            out.push_str(&format!("    expect: {}\n", format_yaml_scalar(expect)));
        }
        if let Some(map) = step.args.as_object() {
            let sorted: BTreeMap<&String, &Value> = map.iter().collect();
            for (k, v) in sorted {
                out.push_str(&format!("    {k}: {}\n", format_yaml_scalar(v)));
            }
        }
    }
    out
}

fn format_yaml_scalar(val: &Value) -> String {
    match val {
        Value::Null => "null".to_string(),
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => n.to_string(),
        Value::String(s) => serde_json::to_string(s).unwrap_or_else(|_| "\"\"".to_string()),
        other => serde_json::to_string(other).unwrap_or_else(|_| "null".to_string()),
    }
}

fn parse_yaml_scalar(raw: &str) -> Result<Value, String> {
    let t = raw.trim();
    if t.is_empty() || t == "null" || t == "~" {
        return Ok(Value::Null);
    }
    if t == "true" {
        return Ok(Value::Bool(true));
    }
    if t == "false" {
        return Ok(Value::Bool(false));
    }
    if t.starts_with('"') {
        let s: String = serde_json::from_str(t)
            .map_err(|e| format!("invalid double-quoted scalar {t}: {e}"))?;
        return Ok(Value::String(s));
    }
    if let Some(inner) = t.strip_prefix('\'').and_then(|s| s.strip_suffix('\'')) {
        return Ok(Value::String(inner.replace("''", "'")));
    }
    if t.starts_with('{') || t.starts_with('[') {
        if let Ok(v) = serde_json::from_str::<Value>(t) {
            return Ok(v);
        }
    }
    if let Ok(u) = t.parse::<u64>() {
        return Ok(json!(u));
    }
    if let Ok(i) = t.parse::<i64>() {
        return Ok(json!(i));
    }
    if let Ok(f) = t.parse::<f64>() {
        if f.is_finite() {
            return Ok(json!(f));
        }
    }
    Ok(Value::String(t.to_string()))
}

/// Converts a `/recording/export` trace directly into a Maestro-style YAML flow.
pub fn export_to_yaml(trace: &Value, name: &str) -> Result<String, String> {
    let scenario = export_to_scenario(trace, name)?;
    Ok(export_scenario_to_yaml(&scenario))
}

/// Parses a flat Maestro-style YAML flow emitted by `export_scenario_to_yaml`
/// back into a validated `Scenario`.
pub fn import_from_yaml(yaml: &str) -> Result<Scenario, String> {
    let mut schema_version: Option<u32> = None;
    let mut name: Option<String> = None;
    let mut kind = "scenario".to_string();
    let mut description: Option<String> = None;
    let mut steps: Vec<Step> = Vec::new();
    let mut in_steps = false;

    for (line_idx, raw_line) in yaml.lines().enumerate() {
        let line_no = line_idx + 1;
        let trimmed = raw_line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let indent = raw_line.len() - raw_line.trim_start().len();

        if indent == 0 {
            in_steps = false;
            let (k, v) = trimmed
                .split_once(':')
                .ok_or_else(|| format!("yaml line {line_no}: expected key: value"))?;
            let key = k.trim();
            let val = v.trim();
            match key {
                "schema_version" => {
                    let parsed = val.parse::<u32>().map_err(|_| {
                        format!("yaml line {line_no}: invalid schema_version '{val}'")
                    })?;
                    schema_version = Some(parsed);
                }
                "name" => {
                    name = Some(
                        parse_yaml_scalar(val)?
                            .as_str()
                            .ok_or_else(|| format!("yaml line {line_no}: name must be a string"))?
                            .to_string(),
                    );
                }
                "kind" => {
                    kind = parse_yaml_scalar(val)?
                        .as_str()
                        .ok_or_else(|| format!("yaml line {line_no}: kind must be a string"))?
                        .to_string();
                }
                "description" => {
                    description = parse_yaml_scalar(val)?.as_str().map(str::to_string);
                }
                "steps" => {
                    in_steps = true;
                }
                other => {
                    return Err(format!(
                        "yaml line {line_no}: unknown top-level key '{other}'"
                    ));
                }
            }
            continue;
        }

        if !in_steps {
            return Err(format!(
                "yaml line {line_no}: unexpected indented line outside 'steps:'"
            ));
        }

        if let Some(rest) = trimmed.strip_prefix("- ") {
            let (k, v) = rest
                .split_once(':')
                .ok_or_else(|| format!("yaml line {line_no}: expected '- action: <name>'"))?;
            if k.trim() != "action" {
                return Err(format!(
                    "yaml line {line_no}: step item must start with 'action:', found '{}'",
                    k.trim()
                ));
            }
            let action = parse_yaml_scalar(v)?
                .as_str()
                .ok_or_else(|| format!("yaml line {line_no}: action must be a string"))?
                .to_string();
            steps.push(Step {
                action,
                args: json!({}),
                expect: Some(json!({ "ok": true })),
            });
        } else {
            let (k, v) = trimmed
                .split_once(':')
                .ok_or_else(|| format!("yaml line {line_no}: expected step arg 'key: value'"))?;
            let current = steps.last_mut().ok_or_else(|| {
                format!("yaml line {line_no}: step argument before any '- action:' item")
            })?;
            let parsed_val = parse_yaml_scalar(v)?;
            let key = k.trim();
            if key == "expect" {
                current.expect = Some(parsed_val);
            } else if let Some(map) = current.args.as_object_mut() {
                map.insert(key.to_string(), parsed_val);
            }
        }
    }

    let schema_version =
        schema_version.ok_or_else(|| "yaml missing required 'schema_version'".to_string())?;
    let name = name.ok_or_else(|| "yaml missing required 'name'".to_string())?;

    let scenario = Scenario {
        schema_version,
        name,
        kind,
        description,
        tags: vec!["recorded".to_string()],
        steps,
        assertions: vec![Assertion {
            pred: "state".to_string(),
            target: "bridge".to_string(),
            value: Some(json!("IDLE")),
        }],
    };
    scenario
        .validate()
        .map_err(|e| format!("yaml scenario validation failed: {e}"))?;
    Ok(scenario)
}

/// Loads a scenario from JSON or Maestro-style YAML based on file extension.
pub fn load_scenario_from_path(path: &Path) -> Result<Scenario, String> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase());
    match ext.as_deref() {
        Some("yaml") | Some("yml") => {
            let content = std::fs::read_to_string(path)
                .map_err(|e| format!("IO error reading {}: {e}", path.display()))?;
            import_from_yaml(&content)
        }
        _ => Scenario::load_from_file(path).map_err(|e| e.to_string()),
    }
}

/// Converts a `/recording/export` trace into a native blackbox scenario.
///
/// Mapping (bridge action → DSL step):
/// - `tap`   → `tap {node, rev: "$tree.rev"}` — rev is re-resolved at
///   verify-at-execute time during replay, never pinned from the recording.
/// - `type`  → `type {node, text, rev: "$tree.rev"}`
/// - `keypress BACK` → `back {}`; other keys → `keypress {key}`
/// - `pause` → `wait_for {ms}` — a logical gap; deterministic replay collapses
///   pauses to ordering (no sleeps in scenarios).
///
/// Recorded node indices are positions in the tree captured at record time;
/// replay verifies they still index an existing node before executing.
pub fn export_to_scenario(trace: &Value, name: &str) -> Result<Scenario, String> {
    let actions = trace
        .get("actions")
        .and_then(|a| a.as_array())
        .ok_or_else(|| "trace has no `actions` array".to_string())?;

    let mut steps = vec![Step {
        action: "device_tree".to_string(),
        args: json!({}),
        expect: Some(json!({ "rev": "> 0" })),
    }];

    for action in actions {
        let kind = action.get("action").and_then(|v| v.as_str()).unwrap_or("");
        let node_index = action
            .get("node")
            .and_then(|n| n.get("index"))
            .and_then(|i| i.as_u64());

        let step = match kind {
            "tap" => {
                let idx = node_index.ok_or_else(|| {
                    format!("tap action seq {:?} has no node index", action.get("seq"))
                })?;
                Step {
                    action: "tap".to_string(),
                    args: json!({ "node": idx, "rev": "$tree.rev" }),
                    expect: Some(json!({ "ok": true })),
                }
            }
            "type" => {
                let idx = node_index.ok_or_else(|| {
                    format!("type action seq {:?} has no node index", action.get("seq"))
                })?;
                let text = action.get("value").and_then(|v| v.as_str()).unwrap_or("");
                Step {
                    action: "type".to_string(),
                    args: json!({ "node": idx, "text": text, "rev": "$tree.rev" }),
                    expect: Some(json!({ "ok": true })),
                }
            }
            "keypress" => {
                let key = action
                    .get("key")
                    .and_then(|v| v.as_str())
                    .unwrap_or("ENTER");
                if key == "BACK" {
                    Step {
                        action: "back".to_string(),
                        args: json!({}),
                        expect: Some(json!({ "ok": true })),
                    }
                } else {
                    Step {
                        action: "keypress".to_string(),
                        args: json!({ "key": key }),
                        expect: Some(json!({ "ok": true })),
                    }
                }
            }
            "pause" => {
                let ms = action.get("ms").and_then(|v| v.as_u64()).unwrap_or(0);
                Step {
                    action: "wait_for".to_string(),
                    args: json!({ "ms": ms }),
                    expect: Some(json!({ "ok": true })),
                }
            }
            other => return Err(format!("unsupported recorded action: {other}")),
        };
        steps.push(step);
    }

    Ok(Scenario {
        schema_version: 1,
        name: name.to_string(),
        kind: "scenario".to_string(),
        description: Some(format!(
            "Recorded workflow exported from /recording/export (count {})",
            actions.len()
        )),
        tags: vec!["recorded".to_string()],
        steps,
        assertions: vec![Assertion {
            pred: "state".to_string(),
            target: "bridge".to_string(),
            value: Some(json!("IDLE")),
        }],
    })
}

/// Renders a TypeScript codemode script: an ordered sequence of calls to the
/// 6 frozen MCP tools (`device_tree`, `tap`, `type`, `keypress`, `wait_for`,
/// `back`). Node indices and rev placeholders mirror the scenario export;
/// comments carry the recorded node identity for readability.
pub fn export_to_codemode(trace: &Value, name: &str) -> String {
    let actions = trace
        .get("actions")
        .and_then(|a| a.as_array())
        .cloned()
        .unwrap_or_default();

    let mut out = String::new();
    out.push_str(&format!(
        "// Texure workflow replay: {name}\n\
         // Generated by `texure-blackbox record` (ticket #24). Tool set frozen at 6:\n\
         // device_tree, tap, type, keypress, wait_for, back.\n\
         // Node indices refer to the tree returned by the device_tree call below;\n\
         // verify-at-execute re-resolves rev from the live tree at replay time.\n\n\
         export async function runWorkflow(mcp: any): Promise<void> {{\n"
    ));
    out.push_str("  await mcp.callTool(\"device_tree\", {});\n");

    for action in &actions {
        let kind = action.get("action").and_then(|v| v.as_str()).unwrap_or("");
        let seq = action.get("seq").and_then(|v| v.as_u64()).unwrap_or(0);
        let t = action.get("t").and_then(|v| v.as_u64()).unwrap_or(0);

        // Human-readable node trail in a comment (identity snapshot).
        let node_comment = action
            .get("node")
            .map(|n| {
                let id = n.get("id").and_then(|v| v.as_str()).unwrap_or("null");
                let text = n.get("text").and_then(|v| v.as_str()).unwrap_or("");
                let cls = n.get("cls").and_then(|v| v.as_str()).unwrap_or("");
                format!("{id} {cls} \"{text}\"")
            })
            .unwrap_or_default();

        match kind {
            "tap" => {
                let idx = action
                    .get("node")
                    .and_then(|n| n.get("index"))
                    .and_then(|i| i.as_u64())
                    .unwrap_or(0);
                out.push_str(&format!(
                    "  // seq {seq} t={t}ms tap {node_comment}\n\
                     await mcp.callTool(\"tap\", {{ \"node\": {idx}, \"rev\": \"$tree.rev\" }});\n"
                ));
            }
            "type" => {
                let idx = action
                    .get("node")
                    .and_then(|n| n.get("index"))
                    .and_then(|i| i.as_u64())
                    .unwrap_or(0);
                let text = action.get("value").and_then(|v| v.as_str()).unwrap_or("");
                out.push_str(&format!(
                    "  // seq {seq} t={t}ms type {node_comment}\n\
                     await mcp.callTool(\"type\", {{ \"node\": {idx}, \"text\": \"{text}\", \"rev\": \"$tree.rev\" }});\n"
                ));
            }
            "keypress" => {
                let key = action
                    .get("key")
                    .and_then(|v| v.as_str())
                    .unwrap_or("ENTER");
                out.push_str(&format!(
                    "  // seq {seq} t={t}ms keypress {key}\n\
                     await mcp.callTool(\"keypress\", {{ \"key\": \"{key}\" }});\n"
                ));
            }
            "pause" => {
                let ms = action.get("ms").and_then(|v| v.as_u64()).unwrap_or(0);
                out.push_str(&format!(
                    "  // seq {seq} t={t}ms pause gap {ms}ms\n\
                     await mcp.callTool(\"wait_for\", {{ \"ms\": {ms} }});\n"
                ));
            }
            _ => {}
        }
    }

    out.push_str("}\n");
    out
}

#[derive(Debug, Clone, Serialize)]
pub struct ReplayStepOutcome {
    pub index: usize,
    pub action: String,
    pub ok: bool,
    pub reason: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ReplayReport {
    pub scenario: String,
    pub total: usize,
    pub passed: usize,
    pub pass_rate: f64,
    pub outcomes: Vec<ReplayStepOutcome>,
}

/// Deterministically replays a scenario against `client`: each step is
/// verified at execute time (fresh tree + rev before tap/type, response
/// `ok` checks after). No sleeps, no randomness — same scenario + same
/// bridge state ⇒ same report.
pub async fn replay_scenario(scenario: &Scenario, client: &HttpBridgeClient) -> ReplayReport {
    let mut outcomes = Vec::new();

    for (idx, step) in scenario.steps.iter().enumerate() {
        let outcome = execute_step(step, client).await;
        let ok = outcome.is_ok();
        outcomes.push(ReplayStepOutcome {
            index: idx,
            action: step.action.clone(),
            ok,
            reason: outcome.err(),
        });
    }

    let passed = outcomes.iter().filter(|o| o.ok).count();
    let total = outcomes.len();
    let pass_rate = if total == 0 {
        1.0
    } else {
        passed as f64 / total as f64
    };

    ReplayReport {
        scenario: scenario.name.clone(),
        total,
        passed,
        pass_rate,
        outcomes,
    }
}

async fn execute_step(step: &Step, client: &HttpBridgeClient) -> Result<(), String> {
    match step.action.as_str() {
        "device_tree" => {
            let max_depth = step
                .args
                .get("max_depth")
                .and_then(|d| d.as_u64())
                .map(|d| d as u32);
            let subtree = step.args.get("subtree").and_then(|s| s.as_str());
            client
                .get_ui_tree(max_depth, subtree)
                .await
                .map(|_| ())
                .map_err(|e| format!("device_tree failed: {e}"))
        }
        "tap" => {
            let node = step.args.get("node").and_then(|n| n.as_u64()).unwrap_or(0);
            let tree = client
                .get_ui_tree(None, None)
                .await
                .map_err(|e| format!("verify-at-execute: tree refresh failed: {e}"))?;
            let rev = tree.get("rev").and_then(|r| r.as_u64()).unwrap_or(0);
            let node_count = tree
                .get("nodes")
                .and_then(|n| n.as_array())
                .map(|a| a.len() as u64)
                .unwrap_or(0);
            if node >= node_count {
                return Err(format!(
                    "verify-at-execute: node index {node} out of range (tree has {node_count} nodes)"
                ));
            }
            client
                .tap(node, rev, None)
                .await
                .map_err(|e| format!("tap failed: {e}"))?;
            Ok(())
        }
        "type" => {
            let node = step.args.get("node").and_then(|n| n.as_u64()).unwrap_or(0);
            let text = step.args.get("text").and_then(|t| t.as_str()).unwrap_or("");
            let tree = client
                .get_ui_tree(None, None)
                .await
                .map_err(|e| format!("verify-at-execute: tree refresh failed: {e}"))?;
            let rev = tree.get("rev").and_then(|r| r.as_u64()).unwrap_or(0);
            let node_count = tree
                .get("nodes")
                .and_then(|n| n.as_array())
                .map(|a| a.len() as u64)
                .unwrap_or(0);
            if node >= node_count {
                return Err(format!(
                    "verify-at-execute: node index {node} out of range (tree has {node_count} nodes)"
                ));
            }
            client
                .type_text(node, text, rev, None)
                .await
                .map_err(|e| format!("type failed: {e}"))?;
            Ok(())
        }
        "keypress" => {
            let key = step
                .args
                .get("key")
                .and_then(|k| k.as_str())
                .unwrap_or("ENTER");
            client
                .keypress(key)
                .await
                .map_err(|e| format!("keypress failed: {e}"))?;
            Ok(())
        }
        "back" => client
            .back()
            .await
            .map(|_| ())
            .map_err(|e| format!("back failed: {e}")),
        "screenshot" => {
            let scale = step
                .args
                .get("scale")
                .and_then(|s| s.as_f64())
                .map(|s| s as f32);
            let bytes = client
                .screenshot(scale, None)
                .await
                .map_err(|e| format!("screenshot failed: {e}"))?;
            if bytes.len() < 8 || bytes[..8] != [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A] {
                return Err("screenshot did not return PNG magic bytes".to_string());
            }
            Ok(())
        }
        "wait_for" => Ok(()), // logical gap: deterministic replay keeps ordering only
        "recording_start" => client
            .recording_start()
            .await
            .map(|_| ())
            .map_err(|e| format!("recording_start failed: {e}")),
        "recording_stop" => client
            .recording_stop()
            .await
            .map(|_| ())
            .map_err(|e| format!("recording_stop failed: {e}")),
        "recording_export" => client
            .recording_export()
            .await
            .map(|_| ())
            .map_err(|e| format!("recording_export failed: {e}")),
        "recording_clear" => client
            .recording_clear()
            .await
            .map(|_| ())
            .map_err(|e| format!("recording_clear failed: {e}")),
        other => Err(format!("unsupported action in replay: {other}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn demo_trace() -> serde_json::Value {
        json!({
            "recording": false,
            "count": 3,
            "actions": [
                {"seq": 0, "t": 10, "action": "tap",
                 "node": {"index": 2, "id": "btn_go", "text": "Go", "cd": null, "cls": "android.widget.Button", "rev": 42}},
                {"seq": 1, "t": 50, "action": "type",
                 "node": {"index": 3, "id": "input_x", "text": null, "cd": null, "cls": "android.widget.EditText", "rev": 42},
                 "value": "hi"},
                {"seq": 2, "t": 80, "action": "keypress", "node": null, "key": "BACK"},
            ]
        })
    }

    #[test]
    fn export_maps_actions_to_scenario_steps() {
        let sc = export_to_scenario(&demo_trace(), "demo").expect("export");

        let names: Vec<&str> = sc.steps.iter().map(|s| s.action.as_str()).collect();
        assert_eq!(names, ["device_tree", "tap", "type", "back"]);

        // tap resolves rev against the fresh tree at verify-at-execute time
        let tap = &sc.steps[1];
        assert_eq!(tap.args["node"], 2);
        assert_eq!(tap.args["rev"], "$tree.rev");

        let typing = &sc.steps[2];
        assert_eq!(typing.args["node"], 3);
        assert_eq!(typing.args["text"], "hi");

        sc.validate().expect("exported scenario must validate");
    }

    #[test]
    fn codemode_script_contains_tool_sequence() {
        let script = export_to_codemode(&demo_trace(), "demo");
        assert!(script.contains("callTool(\"device_tree\""), "{script}");
        assert!(script.contains("callTool(\"tap\""), "{script}");
        assert!(script.contains("callTool(\"type\""), "{script}");
        // BACK keypress maps to the frozen keypress tool
        assert!(
            script.contains("callTool(\"keypress\", { \"key\": \"BACK\" }"),
            "{script}"
        );
    }

    #[tokio::test]
    async fn l2_record_and_replay_against_fake_bridge() {
        use crate::client_http::HttpBridgeClient;
        use crate::fake_bridge::{FakeBridgeConfig, FakeBridgeServer};

        let workspace_root = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");

        // RECORD: run actions against a FakeBridge with recording active.
        let mut source = FakeBridgeServer::start(FakeBridgeConfig {
            scenario_name: "static_screen".to_string(),
            root_dir: workspace_root.to_string(),
            port: 0,
            token: "test-token".to_string(),
        })
        .await
        .expect("fake bridge start");

        let client = HttpBridgeClient::new(
            format!("http://127.0.0.1:{}", source.addr.port()),
            Some("test-token".to_string()),
        )
        .with_client_id("recording-test-client");

        client.recording_start().await.expect("recording start");
        client.tap(0, 42, None).await.expect("recorded tap");
        client.tap(1, 42, None).await.expect("recorded tap 2");
        let export = client.recording_export().await.expect("export");
        client.recording_stop().await.expect("recording stop");
        source.stop();

        assert_eq!(export["count"], 2);

        let scenario = export_to_scenario(&export, "recorded_demo").expect("scenario export");
        scenario.validate().expect("valid scenario");

        // REPLAY: deterministic re-execution against a fresh FakeBridge.
        let mut target = FakeBridgeServer::start(FakeBridgeConfig {
            scenario_name: "static_screen".to_string(),
            root_dir: workspace_root.to_string(),
            port: 0,
            token: "test-token".to_string(),
        })
        .await
        .expect("replay target start");

        let tclient = HttpBridgeClient::new(
            format!("http://127.0.0.1:{}", target.addr.port()),
            Some("test-token".to_string()),
        )
        .with_client_id("recording-replay-client");

        let report = replay_scenario(&scenario, &tclient).await;
        target.stop();

        assert_eq!(report.total, 3);
        assert_eq!(report.passed, 3, "report: {report:?}");
        assert_eq!(report.pass_rate, 1.0);
    }

    #[test]
    fn yaml_export_roundtrips_and_rejects_bad_schema_version() {
        let yaml = export_to_yaml(&demo_trace(), "demo_yaml").expect("yaml export");
        assert!(yaml.contains("schema_version: 1"), "{yaml}");
        assert!(yaml.contains("action: \"tap\""), "{yaml}");
        assert!(yaml.contains("rev: \"$tree.rev\""), "{yaml}");

        let parsed = import_from_yaml(&yaml).expect("yaml import");
        assert_eq!(parsed.schema_version, 1);
        assert_eq!(parsed.name, "demo_yaml");
        let names: Vec<&str> = parsed.steps.iter().map(|s| s.action.as_str()).collect();
        assert_eq!(names, ["device_tree", "tap", "type", "back"]);
        assert_eq!(parsed.steps[2].args["text"], "hi");

        let bad = yaml.replace("schema_version: 1", "schema_version: 99");
        assert!(import_from_yaml(&bad).is_err());

        // Preserves device_tree expect metadata instead of dropping to {"ok": true}.
        assert_eq!(parsed.steps[0].expect, Some(json!({ "rev": "> 0" })));

        // Nested object/array args round-trip without turning into strings.
        let mut nested = parsed.clone();
        nested.steps.push(Step {
            action: "keypress".to_string(),
            args: json!({ "key": "ENTER", "meta": { "arr": [1, 2] }, "note": "NaN" }),
            expect: Some(json!({ "ok": true })),
        });
        let nested_yaml = export_scenario_to_yaml(&nested);
        let nested_back = import_from_yaml(&nested_yaml).expect("nested yaml import");
        let last = nested_back.steps.last().expect("keypress step");
        assert_eq!(last.args["meta"], json!({ "arr": [1, 2] }));
        assert_eq!(last.args["note"], json!("NaN"));

        // Non-finite bare float stays a string rather than becoming null.
        assert_eq!(parse_yaml_scalar("NaN").unwrap(), json!("NaN"));
        assert_eq!(parse_yaml_scalar("inf").unwrap(), json!("inf"));

        // Extension-based loader handles .yaml, .yml, and .YAML.
        let dir = tempfile::tempdir().expect("tempdir");
        for ext in ["yaml", "yml", "YAML"] {
            let path = dir.path().join(format!("flow.{ext}"));
            std::fs::write(&path, &nested_yaml).expect("write yaml");
            let loaded = load_scenario_from_path(&path).expect("load yaml");
            assert_eq!(loaded.name, "demo_yaml");
            assert_eq!(loaded.steps.len(), nested.steps.len());
        }
    }
}
