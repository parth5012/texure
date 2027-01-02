//! JUnit XML report generation for `texure-blackbox` runs (issue #554).

use crate::{Report, TestResult};
use std::fs;
use std::path::Path;

/// Escape XML special characters and strip XML 1.0 illegal control chars.
pub fn escape_xml(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            // XML 1.0 forbids C0 control chars except HT, LF, CR.
            '\u{0000}'..='\u{0008}' | '\u{000B}' | '\u{000C}' | '\u{000E}'..='\u{001F}' => {}
            _ => out.push(ch),
        }
    }
    out
}

/// Render a [`Report`] as a UTF-8 JUnit XML document.
pub fn render_junit_xml(report: &Report) -> String {
    let total = report.tests.len();
    let failures = report.tests.iter().filter(|t| t.status == "fail").count();
    let skipped = report
        .tests
        .iter()
        .filter(|t| matches!(t.status.as_str(), "skip" | "device-skip" | "xfail"))
        .count();
    let total_time = format_duration_secs(report.summary.duration_ms);

    let mut xml = String::new();
    xml.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
    xml.push_str(&format!(
        "<testsuites tests=\"{total}\" failures=\"{failures}\" errors=\"0\" skipped=\"{skipped}\" time=\"{total_time}\">\n"
    ));
    xml.push_str(&format!(
        "  <testsuite name=\"texure-blackbox\" tests=\"{total}\" failures=\"{failures}\" errors=\"0\" skipped=\"{skipped}\" time=\"{total_time}\">\n"
    ));
    for result in &report.tests {
        xml.push_str(&render_testcase(result));
    }
    xml.push_str("  </testsuite>\n</testsuites>\n");
    xml
}

/// Write a [`Report`] as JUnit XML to `path`, creating parent directories.
pub fn write_junit_xml(path: &Path, report: &Report) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
    }
    fs::write(path, render_junit_xml(report))
}

fn format_duration_secs(duration_ms: u64) -> String {
    format!("{:.3}", duration_ms as f64 / 1000.0)
}

fn render_testcase(result: &TestResult) -> String {
    let classname = escape_xml(&format!("texure-blackbox.{}", result.target));
    let name = escape_xml(&format!("{}: {}", result.id, result.name));
    let time = format_duration_secs(result.duration_ms);

    match result.status.as_str() {
        "pass" => {
            format!("    <testcase classname=\"{classname}\" name=\"{name}\" time=\"{time}\" />\n")
        }
        "fail" => {
            let reason = result.reason.as_deref().unwrap_or("test failed");
            let msg = escape_xml(reason);
            let mut body = reason.to_string();
            if let Some(ref evidence) = result.evidence_bundle {
                body.push_str(&format!("\nevidence: {evidence}"));
            }
            let body_escaped = escape_xml(&body);
            format!(
                "    <testcase classname=\"{classname}\" name=\"{name}\" time=\"{time}\">\n      <failure type=\"AssertionError\" message=\"{msg}\">{body_escaped}</failure>\n    </testcase>\n"
            )
        }
        status => {
            let skip_type = escape_xml(status);
            let msg = escape_xml(result.reason.as_deref().unwrap_or(status));
            format!(
                "    <testcase classname=\"{classname}\" name=\"{name}\" time=\"{time}\">\n      <skipped type=\"{skip_type}\" message=\"{msg}\" />\n    </testcase>\n"
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ReportSummary;

    fn sample_report() -> Report {
        Report {
            summary: ReportSummary {
                total: 5,
                passed: 1,
                failed: 1,
                xfail: 1,
                skipped: 1,
                device_skipped: 1,
                duration_ms: 4321,
            },
            tests: vec![
                TestResult {
                    id: "BB-A1".to_string(),
                    name: "/ui-tree shape".to_string(),
                    target: "mcp-fake".to_string(),
                    status: "pass".to_string(),
                    duration_ms: 120,
                    reason: None,
                    evidence_bundle: None,
                },
                TestResult {
                    id: "BB-A2".to_string(),
                    name: "Error <with> & \"quotes\" 'apos'".to_string(),
                    target: "mcp-real".to_string(),
                    status: "fail".to_string(),
                    duration_ms: 2500,
                    reason: Some("expected <a> & \"b\" != 'c'\x00\x07".to_string()),
                    evidence_bundle: Some("tmp/evidence/BB-A2".to_string()),
                },
                TestResult {
                    id: "BB-R1".to_string(),
                    name: "Write-first pending".to_string(),
                    target: "mcp-tunnel".to_string(),
                    status: "xfail".to_string(),
                    duration_ms: 100,
                    reason: Some("Unsupported action in MCP test: tunnel_connect".to_string()),
                    evidence_bundle: None,
                },
                TestResult {
                    id: "BB-B12".to_string(),
                    name: "Recording lifecycle".to_string(),
                    target: "mcp-real".to_string(),
                    status: "skip".to_string(),
                    duration_ms: 1,
                    reason: Some("HTTP route only & not MCP".to_string()),
                    evidence_bundle: None,
                },
                TestResult {
                    id: "BB-B5".to_string(),
                    name: "Backgrounded app".to_string(),
                    target: "device".to_string(),
                    status: "device-skip".to_string(),
                    duration_ms: 1600,
                    reason: Some("device test skipped (no phone connected)".to_string()),
                    evidence_bundle: None,
                },
            ],
        }
    }

    #[test]
    fn test_escape_xml_special_and_control_chars() {
        let input = "a&b<c>d\"e'f\x00\x08\x0b\x0c\x0e\x1f\t\n\r";
        let escaped = escape_xml(input);
        assert_eq!(escaped, "a&amp;b&lt;c&gt;d&quot;e&apos;f\t\n\r");
    }

    #[test]
    fn test_render_junit_xml_statuses_counts_and_escaping() {
        let xml = render_junit_xml(&sample_report());
        assert!(xml.starts_with("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n"));
        assert!(xml.contains(
            "<testsuites tests=\"5\" failures=\"1\" errors=\"0\" skipped=\"3\" time=\"4.321\">"
        ));
        assert!(xml.contains(
            "<testsuite name=\"texure-blackbox\" tests=\"5\" failures=\"1\" errors=\"0\" skipped=\"3\" time=\"4.321\">"
        ));
        // Pass testcase has no child failure/skipped element.
        assert!(xml.contains(
            "<testcase classname=\"texure-blackbox.mcp-fake\" name=\"BB-A1: /ui-tree shape\" time=\"0.120\" />"
        ));
        // Fail testcase escapes attributes & body, strips control chars, includes evidence path.
        assert!(xml.contains(
            "name=\"BB-A2: Error &lt;with&gt; &amp; &quot;quotes&quot; &apos;apos&apos;\""
        ));
        assert!(xml.contains(
            "<failure type=\"AssertionError\" message=\"expected &lt;a&gt; &amp; &quot;b&quot; != &apos;c&apos;\">"
        ));
        assert!(xml.contains("evidence: tmp/evidence/BB-A2"));
        // xfail, skip, device-skip map to <skipped type="..."> with message.
        assert!(xml.contains(
            "<skipped type=\"xfail\" message=\"Unsupported action in MCP test: tunnel_connect\" />"
        ));
        assert!(xml.contains("<skipped type=\"skip\" message=\"HTTP route only &amp; not MCP\" />"));
        assert!(xml.contains(
            "<skipped type=\"device-skip\" message=\"device test skipped (no phone connected)\" />"
        ));
        assert!(xml.contains("</testsuite>\n</testsuites>\n"));
    }

    #[test]
    fn test_write_junit_xml_creates_parent_dirs() {
        let tmp = tempfile::tempdir().unwrap();
        let out = tmp.path().join("nested").join("dir").join("report.xml");
        write_junit_xml(&out, &sample_report()).unwrap();
        let content = fs::read_to_string(&out).unwrap();
        assert!(content.contains("<testsuites "));
    }

    #[test]
    fn test_render_junit_xml_empty_report() {
        let report = Report {
            summary: ReportSummary {
                total: 0,
                passed: 0,
                failed: 0,
                xfail: 0,
                skipped: 0,
                device_skipped: 0,
                duration_ms: 0,
            },
            tests: vec![],
        };
        let xml = render_junit_xml(&report);
        assert!(xml.contains(
            "<testsuites tests=\"0\" failures=\"0\" errors=\"0\" skipped=\"0\" time=\"0.000\">"
        ));
        assert!(xml.contains(
            "<testsuite name=\"texure-blackbox\" tests=\"0\" failures=\"0\" errors=\"0\" skipped=\"0\" time=\"0.000\">"
        ));
    }
}
