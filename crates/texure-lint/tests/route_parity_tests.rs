use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;

static TEST_COUNTER: AtomicU64 = AtomicU64::new(1);
static LINT_EXEC_LOCK: Mutex<()> = Mutex::new(());

struct TempLintWorkspace {
    root: PathBuf,
}

impl TempLintWorkspace {
    fn from_repo() -> Self {
        let repo_root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .expect("crates dir")
            .parent()
            .expect("repo root");

        let seq = TEST_COUNTER.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!(
            "texure-route-parity-test-{}-{}",
            std::process::id(),
            seq
        ));
        if root.exists() {
            let _ = fs::remove_dir_all(&root);
        }
        fs::create_dir_all(&root).expect("create temp lint workspace");

        for rel_file in [
            "AGENTS.md",
            "LOG.md",
            "sgconfig.yml",
            "docs/behavior-spec.md",
            "docs/bridge-contract.md",
            "android/bridge/src/main/kotlin/com/texure/bridge/server/BridgeServer.kt",
            "crates/texure-blackbox/src/fake_bridge.rs",
        ] {
            copy_file(&repo_root.join(rel_file), &root.join(rel_file));
        }

        for rel_dir in [
            "lint/ast-grep",
            "contract/fixtures",
            "tests/blackbox/scenarios",
        ] {
            copy_dir_recursive(&repo_root.join(rel_dir), &root.join(rel_dir));
        }

        Self { root }
    }

    fn path(&self, rel: &str) -> PathBuf {
        self.root.join(rel)
    }
}

impl Drop for TempLintWorkspace {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn copy_file(src: &Path, dst: &Path) {
    if let Some(parent) = dst.parent() {
        fs::create_dir_all(parent).expect("create parent dirs");
    }
    fs::copy(src, dst).unwrap_or_else(|e| {
        panic!("failed to copy {} -> {}: {e}", src.display(), dst.display());
    });
}

fn copy_dir_recursive(src: &Path, dst: &Path) {
    fs::create_dir_all(dst).expect("create target dir");
    for entry in fs::read_dir(src).expect("read source dir").flatten() {
        let path = entry.path();
        let target = dst.join(entry.file_name());
        if path.is_dir() {
            copy_dir_recursive(&path, &target);
        } else {
            copy_file(&path, &target);
        }
    }
}

fn path_with_cached_ast_grep() -> std::ffi::OsString {
    let current = std::env::var_os("PATH").unwrap_or_default();
    let mut paths: Vec<PathBuf> = std::env::split_paths(&current).collect();

    if let Some(home) = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")) {
        let npx_cache = PathBuf::from(home).join(".npm/_npx");
        if let Ok(entries) = fs::read_dir(npx_cache) {
            for entry in entries.flatten() {
                let bin_dir = entry.path().join("node_modules/.bin");
                if bin_dir.join("ast-grep").exists()
                    || bin_dir.join("ast-grep.cmd").exists()
                    || bin_dir.join("ast-grep.exe").exists()
                {
                    paths.insert(0, bin_dir);
                }
            }
        }
    }

    std::env::join_paths(paths).expect("join PATH entries")
}

fn run_texure_lint(root: &Path) -> (ExitStatus, String, Value) {
    let _guard = LINT_EXEC_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let report_path = root.join("lint-report.json");
    let bin = env!("CARGO_BIN_EXE_texure-lint");

    let output = Command::new(bin)
        .args(["--root"])
        .arg(root)
        .args(["--report"])
        .arg(&report_path)
        .env("PATH", path_with_cached_ast_grep())
        .output()
        .expect("spawn texure-lint binary");

    let combined = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let report_raw = fs::read_to_string(&report_path).unwrap_or_else(|e| {
        panic!(
            "missing lint report at {}: {e}\noutput:\n{combined}",
            report_path.display()
        )
    });
    let report: Value = serde_json::from_str(&report_raw).expect("valid lint-report.json");
    (output.status, combined, report)
}

fn findings(report: &Value) -> &[Value] {
    report["findings"]
        .as_array()
        .expect("findings array in report")
}

#[test]
fn route_parity_clean_tree_returns_zero_findings() {
    let ws = TempLintWorkspace::from_repo();
    let (status, output, report) = run_texure_lint(&ws.root);

    assert!(
        status.success(),
        "expected clean tree to exit 0, got {status}\n{output}"
    );
    assert_eq!(
        report["summary"]["total"].as_u64(),
        Some(0),
        "expected 0 findings on clean tree, got report: {report:#}"
    );
    assert!(findings(&report).is_empty(), "expected empty findings");
}

#[test]
fn route_parity_drift_renamed_route_in_doc_fails_with_named_fix() {
    let ws = TempLintWorkspace::from_repo();
    let contract_path = ws.path("docs/bridge-contract.md");
    let content = fs::read_to_string(&contract_path).expect("read bridge-contract.md");
    assert!(
        content.contains("### POST /back"),
        "expected ### POST /back in bridge-contract.md"
    );
    let mutated = content.replacen("### POST /back", "### POST /back-renamed", 1);
    fs::write(&contract_path, mutated).expect("write mutated bridge-contract.md");

    let (status, output, report) = run_texure_lint(&ws.root);

    assert!(
        !status.success(),
        "expected texure-lint to exit non-zero on renamed doc route\n{output}"
    );

    let list = findings(&report);
    let has_missing_kotlin = list.iter().any(|f| {
        f["severity"] == "FAIL"
            && f["rule"] == "route-parity/missing-in-kotlin"
            && f["file"]
                == "android/bridge/src/main/kotlin/com/texure/bridge/server/BridgeServer.kt"
            && f["line"].as_u64().unwrap_or(0) >= 1
            && f["message"].as_str().is_some_and(|m| {
                m.contains("POST /back-renamed") && m.contains("add handler in BridgeServer.kt")
            })
    });
    let has_missing_fake = list.iter().any(|f| {
        f["severity"] == "FAIL"
            && f["rule"] == "route-parity/missing-in-fake-bridge"
            && f["file"] == "crates/texure-blackbox/src/fake_bridge.rs"
            && f["line"].as_u64().unwrap_or(0) >= 1
            && f["message"]
                .as_str()
                .is_some_and(|m| m.contains("POST /back-renamed") && m.contains("fake_bridge.rs"))
    });
    let has_undocumented_kotlin = list.iter().any(|f| {
        f["severity"] == "FAIL"
            && f["rule"] == "route-parity/undocumented-route"
            && f["file"]
                == "android/bridge/src/main/kotlin/com/texure/bridge/server/BridgeServer.kt"
            && f["line"].as_u64().unwrap_or(0) >= 1
            && f["message"].as_str().is_some_and(|m| {
                m.contains("POST /back") && m.contains("document it in docs/bridge-contract.md")
            })
    });
    let has_undocumented_fake = list.iter().any(|f| {
        f["severity"] == "FAIL"
            && f["rule"] == "route-parity/undocumented-route"
            && f["file"] == "crates/texure-blackbox/src/fake_bridge.rs"
            && f["line"].as_u64().unwrap_or(0) >= 1
            && f["message"].as_str().is_some_and(|m| {
                m.contains("POST /back") && m.contains("document it in docs/bridge-contract.md")
            })
    });

    assert!(
        has_missing_kotlin && has_missing_fake && has_undocumented_kotlin && has_undocumented_fake,
        "expected bidirectional route-parity findings with named fixes, got:\n{report:#}"
    );
}

#[test]
fn route_parity_drift_removed_route_in_fake_bridge_fails_with_named_fix() {
    let ws = TempLintWorkspace::from_repo();
    let fb_path = ws.path("crates/texure-blackbox/src/fake_bridge.rs");
    let content = fs::read_to_string(&fb_path).expect("read fake_bridge.rs");
    assert!(
        content.contains("(\"POST\", \"/back\")"),
        "expected (\"POST\", \"/back\") in fake_bridge.rs"
    );
    let mutated = content.replacen("(\"POST\", \"/back\")", "(\"_REMOVED\", \"/back\")", 1);
    fs::write(&fb_path, mutated).expect("write mutated fake_bridge.rs");

    let (status, output, report) = run_texure_lint(&ws.root);

    assert!(
        !status.success(),
        "expected texure-lint to exit non-zero on removed fake_bridge route\n{output}"
    );
    let matched = findings(&report).iter().any(|f| {
        f["severity"] == "FAIL"
            && f["rule"] == "route-parity/missing-in-fake-bridge"
            && f["file"] == "crates/texure-blackbox/src/fake_bridge.rs"
            && f["line"].as_u64().unwrap_or(0) >= 1
            && f["message"].as_str().is_some_and(|m| {
                m.contains("POST /back")
                    && m.contains("docs/bridge-contract.md:")
                    && m.contains("add (\"POST\", \"/back\") arm in fake_bridge.rs")
            })
    });
    assert!(
        matched,
        "expected route-parity/missing-in-fake-bridge finding with named fix, got:\n{report:#}"
    );
}

#[test]
fn route_parity_drift_removed_route_in_kotlin_fails_with_named_fix() {
    let ws = TempLintWorkspace::from_repo();
    let kt_path =
        ws.path("android/bridge/src/main/kotlin/com/texure/bridge/server/BridgeServer.kt");
    let content = fs::read_to_string(&kt_path).expect("read BridgeServer.kt");
    assert!(
        content.contains("method == Method.POST && uri == \"/back\""),
        "expected POST /back route check in BridgeServer.kt"
    );
    let mutated = content.replacen("method == Method.POST && uri == \"/back\"", "false", 1);
    fs::write(&kt_path, mutated).expect("write mutated BridgeServer.kt");

    let (status, output, report) = run_texure_lint(&ws.root);

    assert!(
        !status.success(),
        "expected texure-lint to exit non-zero on removed BridgeServer.kt route\n{output}"
    );
    let matched = findings(&report).iter().any(|f| {
        f["severity"] == "FAIL"
            && f["rule"] == "route-parity/missing-in-kotlin"
            && f["file"]
                == "android/bridge/src/main/kotlin/com/texure/bridge/server/BridgeServer.kt"
            && f["line"].as_u64().unwrap_or(0) >= 1
            && f["message"].as_str().is_some_and(|m| {
                m.contains("POST /back")
                    && m.contains("docs/bridge-contract.md:")
                    && m.contains("add handler in BridgeServer.kt")
            })
    });
    assert!(
        matched,
        "expected route-parity/missing-in-kotlin finding with named fix, got:\n{report:#}"
    );
}

#[test]
fn route_parity_drift_undocumented_route_in_fake_bridge_fails_with_named_fix() {
    let ws = TempLintWorkspace::from_repo();
    let fb_path = ws.path("crates/texure-blackbox/src/fake_bridge.rs");
    let content = fs::read_to_string(&fb_path).expect("read fake_bridge.rs");
    let target = "(\"POST\", \"/back\") => {";
    assert!(
        content.contains(target),
        "expected target arm in fake_bridge.rs"
    );
    let mutated = content.replacen(
        target,
        "(\"POST\", \"/undocumented-probe\") => { unreachable!(); }\n        (\"POST\", \"/back\") => {",
        1,
    );
    fs::write(&fb_path, mutated).expect("write mutated fake_bridge.rs");

    let (status, output, report) = run_texure_lint(&ws.root);

    assert!(
        !status.success(),
        "expected texure-lint to exit non-zero on undocumented route\n{output}"
    );
    let matched = findings(&report).iter().any(|f| {
        f["severity"] == "FAIL"
            && f["rule"] == "route-parity/undocumented-route"
            && f["file"] == "crates/texure-blackbox/src/fake_bridge.rs"
            && f["line"].as_u64().unwrap_or(0) >= 1
            && f["message"].as_str().is_some_and(|m| {
                m.contains("POST /undocumented-probe")
                    && m.contains(
                        "document it in docs/bridge-contract.md first or remove the route",
                    )
            })
    });
    assert!(
        matched,
        "expected route-parity/undocumented-route finding with named fix, got:\n{report:#}"
    );
}
