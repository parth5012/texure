use super::docs_gate::Finding;
use regex::Regex;
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::sync::LazyLock;

const CONTRACT_DOC: &str = "docs/bridge-contract.md";
const KOTLIN_SERVER: &str =
    "android/bridge/src/main/kotlin/com/texure/bridge/server/BridgeServer.kt";
const FAKE_BRIDGE: &str = "crates/texure-blackbox/src/fake_bridge.rs";

type RouteMap = BTreeMap<(String, String), usize>;

static DOC_ROUTE_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^#{3,4}\s+([A-Z]+)\s+(/[^\s(]+)").unwrap());

static KOTLIN_ROUTE_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"method\s*==\s*Method\.([A-Z]+)\s*&&\s*uri\s*==\s*"(/[^"]*)""#).unwrap()
});

static FAKE_ROUTE_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"\(\s*"([A-Z]+)"\s*,\s*"(/[^"]*)"\s*,?\s*\)"#).unwrap());

/// Check bidirectional route parity between `docs/bridge-contract.md`,
/// `BridgeServer.kt`, and `fake_bridge.rs`.
pub fn check_route_parity(root_dir: &Path) -> Vec<Finding> {
    let mut findings = Vec::new();

    let contract_content = match read_target(root_dir, CONTRACT_DOC, &mut findings) {
        Some(c) => c,
        None => return findings,
    };
    let kotlin_content = match read_target(root_dir, KOTLIN_SERVER, &mut findings) {
        Some(c) => c,
        None => return findings,
    };
    let fake_content = match read_target(root_dir, FAKE_BRIDGE, &mut findings) {
        Some(c) => c,
        None => return findings,
    };

    let contract_routes = parse_contract_routes(&contract_content);
    if contract_routes.is_empty() {
        findings.push(Finding {
            severity: "FAIL".to_string(),
            rule: "route-parity/empty-contract".to_string(),
            file: CONTRACT_DOC.to_string(),
            line: 1,
            message: format!("No route headings found in {CONTRACT_DOC}"),
        });
        return findings;
    }

    let kotlin_routes = parse_kotlin_routes(&kotlin_content);
    let fake_routes = parse_fake_bridge_routes(&fake_content);

    let kotlin_anchor = find_anchor_line(&kotlin_content, "override fun serveHttp(")
        .or_else(|| kotlin_routes.values().copied().min())
        .unwrap_or(1);
    let fake_anchor = find_anchor_line(&fake_content, "match (method, path)")
        .or_else(|| fake_routes.values().copied().min())
        .unwrap_or(1);

    for ((method, path), doc_line) in &contract_routes {
        let key = (method.clone(), path.clone());
        if !kotlin_routes.contains_key(&key) {
            findings.push(Finding {
                severity: "FAIL".to_string(),
                rule: "route-parity/missing-in-kotlin".to_string(),
                file: KOTLIN_SERVER.to_string(),
                line: kotlin_anchor,
                message: format!(
                    "Route '{method} {path}' ({CONTRACT_DOC}:{doc_line}) missing in BridgeServer.kt — add handler in BridgeServer.kt or remove from {CONTRACT_DOC}"
                ),
            });
        }
        if !fake_routes.contains_key(&key) {
            findings.push(Finding {
                severity: "FAIL".to_string(),
                rule: "route-parity/missing-in-fake-bridge".to_string(),
                file: FAKE_BRIDGE.to_string(),
                line: fake_anchor,
                message: format!(
                    "Route '{method} {path}' ({CONTRACT_DOC}:{doc_line}) missing in fake_bridge.rs — add (\"{method}\", \"{path}\") arm in fake_bridge.rs or remove from {CONTRACT_DOC}"
                ),
            });
        }
    }

    report_undocumented(
        &contract_routes,
        &kotlin_routes,
        KOTLIN_SERVER,
        &mut findings,
    );
    report_undocumented(&contract_routes, &fake_routes, FAKE_BRIDGE, &mut findings);

    findings
}

fn read_target(root_dir: &Path, rel_path: &str, findings: &mut Vec<Finding>) -> Option<String> {
    let full = root_dir.join(rel_path);
    if !full.exists() {
        findings.push(Finding {
            severity: "FAIL".to_string(),
            rule: "route-parity/file-missing".to_string(),
            file: rel_path.to_string(),
            line: 1,
            message: format!("Required route-parity target '{rel_path}' not found"),
        });
        return None;
    }
    match fs::read_to_string(&full) {
        Ok(content) => Some(content),
        Err(err) => {
            findings.push(Finding {
                severity: "FAIL".to_string(),
                rule: "route-parity/read-error".to_string(),
                file: rel_path.to_string(),
                line: 1,
                message: format!("Failed to read '{rel_path}': {err}"),
            });
            None
        }
    }
}

fn report_undocumented(
    contract: &RouteMap,
    impl_routes: &RouteMap,
    impl_file: &str,
    findings: &mut Vec<Finding>,
) {
    for ((method, path), line) in impl_routes {
        if !contract.contains_key(&(method.clone(), path.clone())) {
            findings.push(Finding {
                severity: "FAIL".to_string(),
                rule: "route-parity/undocumented-route".to_string(),
                file: impl_file.to_string(),
                line: *line,
                message: format!(
                    "Route '{method} {path}' in {impl_file} is not in {CONTRACT_DOC} — document it in {CONTRACT_DOC} first or remove the route"
                ),
            });
        }
    }
}

fn find_anchor_line(content: &str, needle: &str) -> Option<usize> {
    content
        .lines()
        .enumerate()
        .find(|(_, line)| line.contains(needle))
        .map(|(idx, _)| idx + 1)
}

fn parse_contract_routes(content: &str) -> RouteMap {
    let mut routes = BTreeMap::new();
    let mut in_fence = false;

    for (idx, line) in content.lines().enumerate() {
        let trimmed = line.trim();
        if trimmed.starts_with("```") {
            in_fence = !in_fence;
            continue;
        }
        if in_fence {
            continue;
        }
        if let Some(caps) = DOC_ROUTE_RE.captures(trimmed) {
            let method = caps[1].to_string();
            let path = caps[2].to_string();
            routes.entry((method, path)).or_insert(idx + 1);
        }
    }

    routes
}

fn parse_kotlin_routes(content: &str) -> RouteMap {
    extract_source_routes(content, &KOTLIN_ROUTE_RE, false)
}

fn parse_fake_bridge_routes(content: &str) -> RouteMap {
    extract_source_routes(content, &FAKE_ROUTE_RE, true)
}

fn extract_source_routes(content: &str, re: &Regex, stop_at_cfg_test: bool) -> RouteMap {
    let (stripped_src, line_starts) = strip_and_index_lines(content, stop_at_cfg_test);
    let mut routes = BTreeMap::new();

    for caps in re.captures_iter(&stripped_src) {
        let m = caps.get(0).expect("full regex match");
        let line_num = line_starts.partition_point(|&start| start <= m.start());
        let method = caps[1].to_string();
        let path = caps[2].to_string();
        routes.entry((method, path)).or_insert(line_num);
    }

    routes
}

fn strip_and_index_lines(content: &str, stop_at_cfg_test: bool) -> (String, Vec<usize>) {
    let mut in_block_comment = false;
    let mut stripped_src = String::with_capacity(content.len());
    let mut line_starts = Vec::new();

    for line in content.lines() {
        let was_in_block_comment = in_block_comment;
        let stripped = strip_line_comments(line, &mut in_block_comment);
        if stop_at_cfg_test
            && !was_in_block_comment
            && stripped.trim_start().starts_with("#[cfg(test)]")
        {
            break;
        }
        line_starts.push(stripped_src.len());
        stripped_src.push_str(&stripped);
        stripped_src.push('\n');
    }

    (stripped_src, line_starts)
}

/// Strip `//` and `/* ... */` comments outside string literals for one line.
fn strip_line_comments(line: &str, in_block_comment: &mut bool) -> String {
    let bytes = line.as_bytes();
    let mut out = String::with_capacity(line.len());
    let mut i = 0;
    let mut in_string = false;

    while i < bytes.len() {
        if *in_block_comment {
            if i + 1 < bytes.len() && bytes[i] == b'*' && bytes[i + 1] == b'/' {
                *in_block_comment = false;
                i += 2;
            } else {
                i += 1;
            }
            continue;
        }

        if in_string {
            let ch = line[i..].chars().next().unwrap();
            out.push(ch);
            if ch == '\\' && i + ch.len_utf8() < bytes.len() {
                i += ch.len_utf8();
                let esc = line[i..].chars().next().unwrap();
                out.push(esc);
                i += esc.len_utf8();
                continue;
            }
            if ch == '"' {
                in_string = false;
            }
            i += ch.len_utf8();
            continue;
        }

        if i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'/' {
            break;
        }
        if i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'*' {
            *in_block_comment = true;
            i += 2;
            continue;
        }

        let ch = line[i..].chars().next().unwrap();
        if ch == '"' {
            in_string = true;
        }
        out.push(ch);
        i += ch.len_utf8();
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_route_parity_on_repo() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .parent()
            .unwrap();
        let findings = check_route_parity(root);
        assert!(
            findings.is_empty(),
            "Expected 0 route-parity findings on repo, found: {findings:#?}"
        );
    }

    #[test]
    fn test_parsers_ignore_comments_fences_and_cfg_test() {
        let doc = "### GET /ui-tree\n```md\n### POST /example-only\n```\n#### POST /tag (note)\n";
        let doc_routes = parse_contract_routes(doc);
        assert_eq!(doc_routes.len(), 2);
        assert!(doc_routes.contains_key(&("GET".to_string(), "/ui-tree".to_string())));
        assert!(doc_routes.contains_key(&("POST".to_string(), "/tag".to_string())));

        let kt = "// method == Method.POST && uri == \"/commented\"\n/* method == Method.DELETE && uri == \"/block\" */\nmethod == Method.GET && uri == \"/ws\"\n";
        let kt_routes = parse_kotlin_routes(kt);
        assert_eq!(kt_routes.len(), 1);
        assert!(kt_routes.contains_key(&("GET".to_string(), "/ws".to_string())));

        let fb = "(\"GET\", \"/ws\") => {}\n// (\"POST\", \"/commented\")\n#[cfg(test)]\nmod tests {\n    let _ = (\"POST\", \"/test-only\");\n}\n";
        let fb_routes = parse_fake_bridge_routes(fb);
        assert_eq!(fb_routes.len(), 1);
        assert!(fb_routes.contains_key(&("GET".to_string(), "/ws".to_string())));
    }

    #[test]
    fn test_kotlin_parser_matches_split_line_condition() {
        let kt = "when {\n    method == Method.POST &&\n        uri == \"/split-line\" -> handleSplit()\n}\n";
        let kt_routes = parse_kotlin_routes(kt);
        assert_eq!(
            kt_routes.get(&("POST".to_string(), "/split-line".to_string())),
            Some(&2)
        );
    }

    #[test]
    fn test_extractors_accept_any_http_method_token() {
        let doc = "### HEAD /health\n";
        let doc_routes = parse_contract_routes(doc);
        assert_eq!(
            doc_routes.get(&("HEAD".to_string(), "/health".to_string())),
            Some(&1)
        );

        let kt = "method == Method.OPTIONS && uri == \"/health\" -> handleOptions()\n";
        let kt_routes = parse_kotlin_routes(kt);
        assert_eq!(
            kt_routes.get(&("OPTIONS".to_string(), "/health".to_string())),
            Some(&1)
        );

        let fb = "(\"HEAD\", \"/undocumented-head\") => {}\n";
        let fb_routes = parse_fake_bridge_routes(fb);
        assert_eq!(
            fb_routes.get(&("HEAD".to_string(), "/undocumented-head".to_string())),
            Some(&1)
        );

        let mut findings = Vec::new();
        report_undocumented(&doc_routes, &fb_routes, FAKE_BRIDGE, &mut findings);
        assert_eq!(findings.len(), 1);
        assert_eq!(findings[0].rule, "route-parity/undocumented-route");
        assert!(findings[0].message.contains("HEAD /undocumented-head"));
    }

    #[test]
    fn test_fake_bridge_parser_matches_multiline_arm_and_ignores_commented_cfg_test() {
        let fb = "/*\n#[cfg(test)]\n(\"POST\", \"/commented-out\") => {}\n*/\n(\n    \"POST\",\n    \"/multiline-fb\",\n) => {}\n#[cfg(test)]\nmod tests {\n    let _ = (\"POST\", \"/real-test-only\");\n}\n";
        let fb_routes = parse_fake_bridge_routes(fb);
        assert_eq!(fb_routes.len(), 1);
        assert_eq!(
            fb_routes.get(&("POST".to_string(), "/multiline-fb".to_string())),
            Some(&5)
        );
    }
}
