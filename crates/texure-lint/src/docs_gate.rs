use regex::Regex;
use std::fs;
use std::path::Path;
use texure_contract::error::ErrorCode;
use texure_contract::tools::FROZEN_TOOL_NAMES;

#[derive(Debug, Clone)]
pub struct Finding {
    pub severity: String, // "FAIL" | "WARN"
    pub rule: String,
    pub file: String,
    pub line: usize,
    pub message: String,
}

pub fn check_docs_gate(root_dir: &Path) -> Vec<Finding> {
    let mut findings = Vec::new();

    let behavior_spec_path = root_dir.join("docs/behavior-spec.md");
    if !behavior_spec_path.exists() {
        findings.push(Finding {
            severity: "FAIL".to_string(),
            rule: "docs-gate/file-missing".to_string(),
            file: "docs/behavior-spec.md".to_string(),
            line: 1,
            message: "docs/behavior-spec.md not found".to_string(),
        });
        return findings;
    }

    let content = match fs::read_to_string(&behavior_spec_path) {
        Ok(c) => c,
        Err(e) => {
            findings.push(Finding {
                severity: "FAIL".to_string(),
                rule: "docs-gate/read-error".to_string(),
                file: "docs/behavior-spec.md".to_string(),
                line: 1,
                message: format!("Failed to read docs/behavior-spec.md: {e}"),
            });
            return findings;
        }
    };

    // Expected full BB suite IDs
    let all_expected_bb_ids = [
        "BB-A0", "BB-A1", "BB-A2", "BB-A3", "BB-A4", "BB-A5", "BB-A6", "BB-A7", "BB-B1", "BB-B2",
        "BB-B3", "BB-B4", "BB-B5", "BB-B6", "BB-B7", "BB-B8", "BB-B9", "BB-B10", "BB-B11",
        "BB-B12", "BB-B13", "BB-B14", "BB-B15", "BB-B16", "BB-B17", "BB-B18", "BB-C1", "BB-C2",
        "BB-C3", "BB-C4", "BB-C5", "BB-C6", "BB-C7", "BB-C8",
        // Group R: remote tunnel/gateway/Shizuku/pairing (map 9 #41, write-first)
        "BB-R1", "BB-R2", "BB-R3", "BB-R4", "BB-R5", "BB-R6", "BB-R7", "BB-R8", "BB-R9", "BB-R10",
        "BB-R11", "BB-R12", "BB-R13",
        // Group R tunnel hardening (map 25 #152/#153/#154), MIUI warning (map 26 #157), & Android 16 LNP (map 27 #161, write-first)
        "BB-R14", "BB-R15", "BB-R16", "BB-R17", "BB-R18", "BB-R19", "BB-R20",
        // Group N: in-app network mocking & inspection (map 14 #69)
        "BB-N1", "BB-N2", "BB-N3",
        // Group S: application state seeding & snapshots (map 15 #74)
        "BB-S1", "BB-S2", "BB-S3",
        // Group L: in-app logcat ring buffer & diagnostic query (map 17 #82)
        "BB-L1", "BB-L2", "BB-L3",
        // Group D: deep-link & push notification simulation (map 18 #87)
        "BB-D1", "BB-D2", "BB-D3",
        // Group X: accessibility & layout stress simulation (map 19 #91)
        "BB-X1", "BB-X2", "BB-X3",
        // Group P: MCP protocol & typed tool results alignment (map 20 #135, write-first)
        "BB-P1", "BB-P2", "BB-P3", "BB-P4",
        // Group E: uncovered error taxonomy & state-error surfaces (map 23 #145, write-first)
        "BB-E1", "BB-E2", "BB-E3", "BB-E4",
        // Group F: flow export & FakeBridge TCP serve (map 40 #220, write-first #215)
        "BB-F1", "BB-F2",
    ];

    let mut mapped_bb_ids: std::collections::HashMap<String, usize> =
        std::collections::HashMap::new();
    let mut behavior_rows = Vec::new();

    static BB_REGEX: std::sync::LazyLock<Regex> =
        std::sync::LazyLock::new(|| Regex::new(r"BB-(?:[A-C]|R|N|S|L|D|X|P|E|F)[0-9]+").unwrap());

    let lines: Vec<&str> = content.lines().collect();
    let mut in_table = false;
    let mut has_test_id_column = false;
    let mut test_id_col_idx = None;
    let mut behavior_col_idx = None;

    for (line_num, line) in lines.iter().enumerate() {
        let trimmed = line.trim();
        if trimmed.starts_with('|') && trimmed.ends_with('|') {
            let inner = trimmed
                .strip_prefix('|')
                .and_then(|s| s.strip_suffix('|'))
                .unwrap_or(trimmed);
            let cells: Vec<String> = inner.split('|').map(|s| s.trim().to_string()).collect();

            if cells.is_empty() {
                continue;
            }

            if cells
                .iter()
                .all(|c| c.chars().all(|ch| ch == '-' || ch == ':'))
            {
                // Separator line
                in_table = true;
                continue;
            }

            if !in_table {
                // Header row
                behavior_col_idx = cells.iter().position(|c| {
                    c.eq_ignore_ascii_case("behavior") || c.eq_ignore_ascii_case("tool")
                });
                test_id_col_idx = cells.iter().position(|c| {
                    c.eq_ignore_ascii_case("test id") || c.eq_ignore_ascii_case("test")
                });
                has_test_id_column = test_id_col_idx.is_some();
            } else if test_id_col_idx.is_some() {
                // Data row
                let behavior_name = behavior_col_idx
                    .and_then(|idx| cells.get(idx))
                    .cloned()
                    .unwrap_or_default();
                if behavior_name.is_empty() || behavior_name.starts_with("---") {
                    continue;
                }

                let test_id_str = test_id_col_idx
                    .and_then(|idx| cells.get(idx))
                    .cloned()
                    .unwrap_or_default();
                let found_ids: Vec<String> = BB_REGEX
                    .find_iter(&test_id_str)
                    .map(|m| m.as_str().to_string())
                    .collect();

                behavior_rows.push((line_num + 1, behavior_name.clone(), found_ids.clone()));

                if found_ids.is_empty() {
                    findings.push(Finding {
                        severity: "FAIL".to_string(),
                        rule: "docs-gate/behavior-unmapped".to_string(),
                        file: "docs/behavior-spec.md".to_string(),
                        line: line_num + 1,
                        message: format!("Behavior row '{}' missing blackbox Test ID mapping (expected BB-<group><n>)", behavior_name),
                    });
                } else {
                    for id in found_ids {
                        mapped_bb_ids.entry(id).or_insert(line_num + 1);
                    }
                }
            }
        } else {
            in_table = false;
            has_test_id_column = false;
            test_id_col_idx = None;
            behavior_col_idx = None;
        }
    }

    if !has_test_id_column && behavior_rows.is_empty() {
        findings.push(Finding {
            severity: "FAIL".to_string(),
            rule: "docs-gate/no-tables".to_string(),
            file: "docs/behavior-spec.md".to_string(),
            line: 1,
            message: "No behavior tables with Test ID column found in docs/behavior-spec.md"
                .to_string(),
        });
    }

    // Check bidirectional: Every expected BB test ID must be covered by behavior-spec,
    // and every mapped ID must belong to the known expected set.
    for expected_id in all_expected_bb_ids {
        if !mapped_bb_ids.contains_key(expected_id) {
            findings.push(Finding {
                severity: "FAIL".to_string(),
                rule: "docs-gate/unmapped-blackbox-id".to_string(),
                file: "docs/behavior-spec.md".to_string(),
                line: 1,
                message: format!("Blackbox test ID '{}' has no corresponding behavior row in docs/behavior-spec.md", expected_id),
            });
        }
    }
    for (mapped_id, mapped_line) in &mapped_bb_ids {
        if !all_expected_bb_ids.contains(&mapped_id.as_str()) {
            findings.push(Finding {
                severity: "FAIL".to_string(),
                rule: "docs-gate/unknown-blackbox-id".to_string(),
                file: "docs/behavior-spec.md".to_string(),
                line: *mapped_line,
                message: format!("Unknown blackbox test ID '{}' in docs/behavior-spec.md is not registered in expected test list", mapped_id),
            });
        }
    }

    // Check docs/bridge-contract.md for frozen tool list and contract routes
    let contract_path = root_dir.join("docs/bridge-contract.md");
    if contract_path.exists() {
        if let Ok(c_content) = fs::read_to_string(&contract_path) {
            for tool in FROZEN_TOOL_NAMES {
                if !c_content.contains(tool) {
                    findings.push(Finding {
                        severity: "FAIL".to_string(),
                        rule: "docs-gate/frozen-tool-missing".to_string(),
                        file: "docs/bridge-contract.md".to_string(),
                        line: 1,
                        message: format!(
                            "Frozen tool '{tool}' missing from docs/bridge-contract.md"
                        ),
                    });
                }
            }

            for code in &ErrorCode::ALL {
                if !c_content.contains(code.as_str()) {
                    findings.push(Finding {
                        severity: "FAIL".to_string(),
                        rule: "docs-gate/error-code-missing".to_string(),
                        file: "docs/bridge-contract.md".to_string(),
                        line: 1,
                        message: format!(
                            "Frozen error code '{}' missing from docs/bridge-contract.md",
                            code.as_str()
                        ),
                    });
                }
            }

            let required_routes = [
                "/ui-tree",
                "/tap",
                "/type",
                "/keypress",
                "/screenshot",
                "/ws",
                "/health",
            ];
            for route in required_routes {
                if !c_content.contains(route) {
                    findings.push(Finding {
                        severity: "FAIL".to_string(),
                        rule: "docs-gate/route-missing".to_string(),
                        file: "docs/bridge-contract.md".to_string(),
                        line: 1,
                        message: format!(
                            "Required contract route '{}' missing from docs/bridge-contract.md",
                            route
                        ),
                    });
                }
            }
        }
    }

    findings.extend(check_nf1_doc_drift(root_dir));
    findings.extend(check_nf4_g11_blast_radius(root_dir));

    findings
}

/// NF-1 doc-drift gate (map 40 #220 / #215):
/// - Every `curl http://<phone-ip>:<port>/<route>` probe in `docs/runbook-device.md`
///   must exist in `docs/bridge-contract.md` and document Bearer auth.
/// - `docs/repo-map.md` must not retain stale `(docs phase)` / `#1–#3` headings,
///   must not reference nonexistent `texure-fakebridge`, and must mark `--target http` live.
/// - `docs/testing-architecture.md` must not reference nonexistent `texure-fakebridge`.
pub fn check_nf1_doc_drift(root_dir: &Path) -> Vec<Finding> {
    let mut findings = Vec::new();
    let contract_content = match fs::read_to_string(root_dir.join("docs/bridge-contract.md")) {
        Ok(c) => Some(c),
        Err(e) => {
            findings.push(Finding {
                severity: "FAIL".to_string(),
                rule: "docs-gate/contract-read-error".to_string(),
                file: "docs/bridge-contract.md".to_string(),
                line: 1,
                message: format!("Failed to read docs/bridge-contract.md: {e}"),
            });
            None
        }
    };

    let runbook_path = root_dir.join("docs/runbook-device.md");
    match fs::read_to_string(&runbook_path) {
        Ok(content) => {
            static PROBE_RE: std::sync::LazyLock<Regex> = std::sync::LazyLock::new(|| {
                Regex::new(r"curl[^\n]*?https?://[^/\s]+(/[a-zA-Z0-9_/-]+)").unwrap()
            });
            for (idx, line) in content.lines().enumerate() {
                if let Some(caps) = PROBE_RE.captures(line) {
                    let route = &caps[1];
                    if let Some(ref c) = contract_content {
                        if !c.contains(route) {
                            findings.push(Finding {
                                severity: "FAIL".to_string(),
                                rule: "docs-gate/runbook-unimplemented-route".to_string(),
                                file: "docs/runbook-device.md".to_string(),
                                line: idx + 1,
                                message: format!(
                                    "Runbook probe references route '{route}' missing from docs/bridge-contract.md — add '{route}' to the contract or switch probe to a contracted route"
                                ),
                            });
                        }
                    }
                    if !line.contains("Authorization: Bearer") {
                        findings.push(Finding {
                            severity: "FAIL".to_string(),
                            rule: "docs-gate/runbook-probe-missing-auth".to_string(),
                            file: "docs/runbook-device.md".to_string(),
                            line: idx + 1,
                            message: format!(
                                "Runbook probe '{route}' omits 'Authorization: Bearer <token>' header required by docs/bridge-contract.md"
                            ),
                        });
                    }
                }
            }
        }
        Err(e) => findings.push(Finding {
            severity: "FAIL".to_string(),
            rule: "docs-gate/doc-read-error".to_string(),
            file: "docs/runbook-device.md".to_string(),
            line: 1,
            message: format!("Failed to read docs/runbook-device.md: {e}"),
        }),
    }

    let repo_map_path = root_dir.join("docs/repo-map.md");
    match fs::read_to_string(&repo_map_path) {
        Ok(content) => {
            for (idx, line) in content.lines().enumerate() {
                if line.contains("(docs phase)") {
                    findings.push(Finding {
                        severity: "FAIL".to_string(),
                        rule: "docs-gate/repo-map-stale-heading".to_string(),
                        file: "docs/repo-map.md".to_string(),
                        line: idx + 1,
                        message: "Stale '(docs phase)' heading in docs/repo-map.md — update to current repo layout".to_string(),
                    });
                }
                if line.contains("builds land via issues #1–#3") {
                    findings.push(Finding {
                        severity: "FAIL".to_string(),
                        rule: "docs-gate/repo-map-stale-heading".to_string(),
                        file: "docs/repo-map.md".to_string(),
                        line: idx + 1,
                        message: "Stale '(builds land via issues #1–#3)' heading in docs/repo-map.md — update to current repo layout".to_string(),
                    });
                }
                if line.contains("texure-fakebridge") {
                    findings.push(Finding {
                        severity: "FAIL".to_string(),
                        rule: "docs-gate/nonexistent-crate".to_string(),
                        file: "docs/repo-map.md".to_string(),
                        line: idx + 1,
                        message: "References nonexistent crate 'texure-fakebridge' — point at crates/texure-blackbox/src/fake_bridge.rs".to_string(),
                    });
                }
                if line.contains("--target http") && line.contains("planned") {
                    findings.push(Finding {
                        severity: "FAIL".to_string(),
                        rule: "docs-gate/repo-map-stale-status".to_string(),
                        file: "docs/repo-map.md".to_string(),
                        line: idx + 1,
                        message: "Command '--target http' is marked 'planned' in docs/repo-map.md — label it FakeBridge-only to match runner.rs".to_string(),
                    });
                }
                if line.contains("--target http")
                    && line.contains("vs device")
                    && !line.contains("FakeBridge-only")
                {
                    findings.push(Finding {
                        severity: "FAIL".to_string(),
                        rule: "docs-gate/repo-map-misleading-target-http".to_string(),
                        file: "docs/repo-map.md".to_string(),
                        line: idx + 1,
                        message: "Command '--target http' runs FakeBridge in runner.rs — label it FakeBridge-only instead of 'vs device'".to_string(),
                    });
                }
            }
        }
        Err(e) => findings.push(Finding {
            severity: "FAIL".to_string(),
            rule: "docs-gate/doc-read-error".to_string(),
            file: "docs/repo-map.md".to_string(),
            line: 1,
            message: format!("Failed to read docs/repo-map.md: {e}"),
        }),
    }

    let testing_arch_path = root_dir.join("docs/testing-architecture.md");
    match fs::read_to_string(&testing_arch_path) {
        Ok(content) => {
            for (idx, line) in content.lines().enumerate() {
                if line.contains("texure-fakebridge") {
                    findings.push(Finding {
                        severity: "FAIL".to_string(),
                        rule: "docs-gate/nonexistent-crate".to_string(),
                        file: "docs/testing-architecture.md".to_string(),
                        line: idx + 1,
                        message: "References nonexistent crate 'texure-fakebridge' — point at crates/texure-blackbox/src/fake_bridge.rs".to_string(),
                    });
                }
            }
        }
        Err(e) => findings.push(Finding {
            severity: "FAIL".to_string(),
            rule: "docs-gate/doc-read-error".to_string(),
            file: "docs/testing-architecture.md".to_string(),
            line: 1,
            message: format!("Failed to read docs/testing-architecture.md: {e}"),
        }),
    }

    findings
}

/// NF-4 G11 blast-radius gate (map 40 #220 / #215):
/// `docs/guardrails.md`, `DECISIONS.md`, and `README.md` must explicitly state
/// that bearer-token compromise grants arbitrary SQL via `/state/db/exec` and
/// outbound HTTP via `/network/execute`, and note the `wss://` companion tunnel
/// / no-TLS-retrofit accepted threat model.
pub fn check_nf4_g11_blast_radius(root_dir: &Path) -> Vec<Finding> {
    let mut findings = Vec::new();
    let targets = [
        ("docs/guardrails.md", "G11 blast-radius note"),
        ("DECISIONS.md", "G11 blast-radius decision entry"),
        ("README.md", "Security section with G11 blast-radius note"),
    ];

    for (rel_path, desc) in targets {
        let full = root_dir.join(rel_path);
        let content = match fs::read_to_string(&full) {
            Ok(c) => c,
            Err(_) => {
                findings.push(Finding {
                    severity: "FAIL".to_string(),
                    rule: "docs-gate/g11-blast-radius-missing".to_string(),
                    file: rel_path.to_string(),
                    line: 1,
                    message: format!("Missing {rel_path} required for {desc}"),
                });
                continue;
            }
        };

        let mut missing: Vec<&str> = ["/state/db/exec", "/network/execute", "wss://"]
            .into_iter()
            .filter(|needle| !content.contains(needle))
            .collect();
        if !content.to_ascii_lowercase().contains("no tls") {
            missing.push("no TLS");
        }

        if !missing.is_empty() {
            findings.push(Finding {
                severity: "FAIL".to_string(),
                rule: "docs-gate/g11-blast-radius-incomplete".to_string(),
                file: rel_path.to_string(),
                line: 1,
                message: format!(
                    "{desc} in {rel_path} is missing required term(s): {} — explicitly document bearer-token blast radius (/state/db/exec SQL, /network/execute outbound HTTP) and wss:// companion tunnel (no TLS retrofit)",
                    missing.join(", ")
                ),
            });
        }
    }

    findings
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_docs_gate_on_repo() {
        let root = Path::new("../../");
        let root = if root.join("docs/behavior-spec.md").exists() {
            root
        } else {
            Path::new(".")
        };
        let findings = check_docs_gate(root);
        let fails: Vec<_> = findings.iter().filter(|f| f.severity == "FAIL").collect();
        assert!(
            fails.is_empty(),
            "Expected 0 FAIL findings, found: {:?}",
            fails
        );
    }

    #[test]
    fn test_nf1_missing_files_fail_and_drift_caught() {
        let base = std::env::temp_dir().join(format!("texure_nf1_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(base.join("docs")).unwrap();
        let findings = check_nf1_doc_drift(&base);
        let rules: Vec<&str> = findings.iter().map(|f| f.rule.as_str()).collect();
        assert!(rules.contains(&"docs-gate/contract-read-error"));
        assert!(rules.contains(&"docs-gate/doc-read-error"));

        fs::write(base.join("docs/bridge-contract.md"), "### GET /ui-tree\n").unwrap();
        fs::write(
            base.join("docs/runbook-device.md"),
            "curl http://192.168.1.5:8765/nope\n",
        )
        .unwrap();
        fs::write(
            base.join("docs/repo-map.md"),
            "## Current (docs phase)\n| Blackbox vs device | `--target http` | live |\n",
        )
        .unwrap();
        fs::write(
            base.join("docs/testing-architecture.md"),
            "texure-fakebridge\n",
        )
        .unwrap();
        let drift_rules: Vec<String> = check_nf1_doc_drift(&base)
            .into_iter()
            .map(|f| f.rule)
            .collect();
        assert!(drift_rules.contains(&"docs-gate/runbook-unimplemented-route".to_string()));
        assert!(drift_rules.contains(&"docs-gate/runbook-probe-missing-auth".to_string()));
        assert!(drift_rules.contains(&"docs-gate/repo-map-stale-heading".to_string()));
        assert!(drift_rules.contains(&"docs-gate/repo-map-misleading-target-http".to_string()));
        assert!(drift_rules.contains(&"docs-gate/nonexistent-crate".to_string()));
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn test_nf4_requires_no_tls_note() {
        let base = std::env::temp_dir().join(format!("texure_nf4_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(base.join("docs")).unwrap();
        let incomplete = "/state/db/exec /network/execute wss://\n";
        fs::write(base.join("docs/guardrails.md"), incomplete).unwrap();
        fs::write(base.join("DECISIONS.md"), incomplete).unwrap();
        fs::write(base.join("README.md"), incomplete).unwrap();
        let findings = check_nf4_g11_blast_radius(&base);
        assert_eq!(findings.len(), 3);
        assert!(findings.iter().all(|f| f.message.contains("no TLS")));
        let _ = fs::remove_dir_all(&base);
    }
}
