"""Zero-device unit tests for `tests/e2e/` runner, selection, WS framing, and evidence."""

from __future__ import annotations

import json
import sys
import tempfile
import unittest
import xml.etree.ElementTree as ET
from pathlib import Path

E2E_DIR = Path(__file__).resolve().parent
if str(E2E_DIR) not in sys.path:
    sys.path.insert(0, str(E2E_DIR))

import run_e2e  # noqa: E402
from harness.bridge_client import find_node, http_json  # noqa: E402
from harness.evidence import write_evidence_bundle  # noqa: E402
from harness.fake_bridge import start_fake_bridge  # noqa: E402
from harness.models import CaseSpec, E2EContext, Status, Tier  # noqa: E402
from harness.ws_client import encode_ws_frame, read_ws_frame, try_pop_ws_frame  # noqa: E402
from suites import execute_case  # noqa: E402


class TestE2EUnit(unittest.TestCase):
    """Self-tests verifying the E2E suite without requiring a connected Android device."""

    def test_select_cases_tiers(self) -> None:
        fast = run_e2e.select_cases(tier="fast")
        fast_ids = {c.case_id for c in fast}
        for expected_id in (
            "fast.l0_l2_rust_gate",
            "fast.companion_vitest",
            "mcp.wait_for_empty_value_rejected",
            "mcp.wait_for_timeout_clamp",
            "mcp.wait_for_transient_retry",
            "mcp.wait_for_deadline_error",
            "server.fake_bridge_serve_health_and_g11",
            "server.yaml_flow_export_replay",
            "server.blackbox_jobs_and_junit",
            "server.observer_header_and_last_crash",
        ):
            self.assertIn(expected_id, fast_ids)
        self.assertFalse(any(c.requires_device for c in fast))
        self.assertFalse(any(c.requires_browser for c in fast))

        device = run_e2e.select_cases(tier="device")
        self.assertTrue(any(c.suite == "mcp_e2e" for c in device))
        self.assertTrue(any(c.suite == "bridge_e2e" for c in device))
        self.assertTrue(any(c.suite == "device_lifecycle_e2e" for c in device))

        full = run_e2e.select_cases(tier="full")
        self.assertEqual(len(full), len(run_e2e.ALL_CASES))

        with self.assertRaises(ValueError):
            run_e2e.select_cases(tier="fast", suites=["no_such_suite"])

    def test_resolve_serial_guards(self) -> None:
        self.assertEqual(run_e2e.resolve_serial("", ["emulator-5554"]), "emulator-5554")
        self.assertEqual(run_e2e.resolve_serial("pixel-9", ["a", "b"]), "pixel-9")
        self.assertEqual(run_e2e.resolve_serial("", []), "")
        with self.assertRaises(RuntimeError):
            run_e2e.resolve_serial("", ["emulator-5554", "emulator-5556"])

    def test_record_without_agent_device_rejected(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            rc = run_e2e.main(["--record", str(Path(tmp) / "out.mp4"), "--dry-run"])
            self.assertEqual(rc, 2)

    def test_dry_run_writes_report_without_device(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            report_path = Path(tmp) / "dry_report.json"
            rc = run_e2e.main(
                [
                    "--tier",
                    "full",
                    "--dry-run",
                    "--out-dir",
                    tmp,
                    "--evidence-dir",
                    tmp,
                    "--report",
                    str(report_path),
                ]
            )
            self.assertEqual(rc, 0)
            data = json.loads(report_path.read_text(encoding="utf-8"))
            self.assertEqual(data["total"], len(run_e2e.ALL_CASES))
            self.assertEqual(data["failed"], 0)
            self.assertEqual(data["skipped"], len(run_e2e.ALL_CASES))

    def test_dry_run_writes_valid_junit_xml_and_omitting_skips_file(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            junit_path = Path(tmp) / "nested" / "e2e.xml"
            rc = run_e2e.main(
                [
                    "--tier",
                    "full",
                    "--dry-run",
                    "--out-dir",
                    tmp,
                    "--evidence-dir",
                    tmp,
                    "--junit",
                    str(junit_path),
                ]
            )
            self.assertEqual(rc, 0)
            self.assertTrue(junit_path.exists())
            root = ET.parse(junit_path).getroot()
            self.assertEqual(root.tag, "testsuites")
            self.assertEqual(int(root.attrib["tests"]), len(run_e2e.ALL_CASES))
            self.assertEqual(int(root.attrib["failures"]), 0)
            self.assertEqual(int(root.attrib["skipped"]), len(run_e2e.ALL_CASES))

            # Omitting --junit must not create a default junit file in out-dir.
            out_dir_no_junit = Path(tmp) / "no_junit"
            rc2 = run_e2e.main(
                [
                    "--tier",
                    "fast",
                    "--dry-run",
                    "--out-dir",
                    str(out_dir_no_junit),
                    "--evidence-dir",
                    str(out_dir_no_junit),
                ]
            )
            self.assertEqual(rc2, 0)
            self.assertEqual(list(out_dir_no_junit.glob("*.xml")), [])

    def test_render_junit_xml_escapes_and_handles_all_statuses(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            ctx = E2EContext(repo_root=Path(tmp), out_dir=Path(tmp), evidence_root=Path(tmp))
            ctx.record("ok_case", "suite_a", Status.PASS, "all good", duration_ms=150)
            ctx.record(
                "fail <case> & \"q\" 'a'",
                "suite_a",
                Status.FAIL,
                "boom <b> & \"err\" 'x'\x00\x07",
                duration_ms=2500,
                evidence_dir="/tmp/ev/fail",
            )
            ctx.record("skip_case", "suite_b", Status.SKIP, "not applicable & skipped", duration_ms=5)
            ctx.record("blocked_case", "suite_b", Status.BLOCKED, "no device <attached>", duration_ms=10)
            ctx.record("xfail_case", "suite_b", Status.PASS, "", duration_ms=0)
            # Simulate an xfail/device-skip status string directly.
            ctx.results[-1].status = "XFAIL"
            ctx.results[-1].detail = "expected failure <todo>"
            xml_text = run_e2e.render_junit_xml(ctx)
            root = ET.fromstring(xml_text)
            self.assertEqual(root.attrib["tests"], "5")
            self.assertEqual(root.attrib["failures"], "1")
            self.assertEqual(root.attrib["errors"], "0")
            self.assertEqual(root.attrib["skipped"], "3")
            self.assertEqual(root.attrib["time"], "2.665")

            suites = {s.attrib["name"]: s for s in root.findall("testsuite")}
            self.assertEqual(set(suites.keys()), {"suite_a", "suite_b"})
            self.assertEqual(suites["suite_a"].attrib["tests"], "2")
            self.assertEqual(suites["suite_a"].attrib["failures"], "1")
            self.assertEqual(suites["suite_b"].attrib["skipped"], "3")

            fail_tc = suites["suite_a"].findall("testcase")[1]
            self.assertEqual(fail_tc.attrib["name"], "fail <case> & \"q\" 'a'")
            failure = fail_tc.find("failure")
            self.assertIsNotNone(failure)
            assert failure is not None
            self.assertEqual(failure.attrib["message"], "boom <b> & \"err\" 'x'")
            self.assertIn("evidence: /tmp/ev/fail", failure.text or "")

            b_cases = suites["suite_b"].findall("testcase")
            self.assertEqual(b_cases[0].find("skipped").attrib["type"], "skip")  # type: ignore[union-attr]
            self.assertEqual(b_cases[1].find("skipped").attrib["type"], "blocked")  # type: ignore[union-attr]
            self.assertEqual(b_cases[2].find("skipped").attrib["type"], "xfail")  # type: ignore[union-attr]

    def test_ws_frame_roundtrip_and_partial_buffer(self) -> None:
        encoded = encode_ws_frame(0x1, b'{"type":"tree_changed","rev":2}')
        # Unmask via read_ws_frame
        offset = 0

        def read_exact(n: int) -> bytes:
            nonlocal offset
            chunk = encoded[offset : offset + n]
            offset += n
            return chunk

        decoded = read_ws_frame(read_exact)
        self.assertEqual(decoded, '{"type":"tree_changed","rev":2}')

        # Non-destructive partial frame check leaves incomplete header/payload untouched
        buf = bytearray(encoded[:3])
        self.assertIsNone(try_pop_ws_frame(buf))
        self.assertEqual(len(buf), 3)
        buf.extend(encoded[3:])
        popped = try_pop_ws_frame(buf)
        self.assertIsNotNone(popped)
        assert popped is not None
        self.assertEqual(popped[2], b'{"type":"tree_changed","rev":2}')
        self.assertEqual(len(buf), 0)

    def test_evidence_bundle_unique_and_failure_recorded_on_write_error(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            b1 = write_evidence_bundle(Path(tmp), "mcp.tap/test", "mcp_e2e", "err1")
            b2 = write_evidence_bundle(Path(tmp), "mcp.tap/test", "mcp_e2e", "err2")
            self.assertNotEqual(b1, b2)

            bad_file = Path(tmp) / "not-a-dir"
            bad_file.write_text("file", encoding="utf-8")
            ctx = E2EContext(repo_root=Path(tmp), out_dir=Path(tmp), evidence_root=bad_file)
            spec = CaseSpec("boom", "unit", Tier.FAST, "boom", fn=lambda _c: (_ for _ in ()).throw(RuntimeError("kapow")))
            status = execute_case(ctx, spec)
            self.assertEqual(status, Status.FAIL)
            self.assertEqual(len(ctx.results), 1)
            self.assertIn("kapow", ctx.results[0].detail)

    def test_fake_bridge_http_and_find_node(self) -> None:
        srv, _state, url = start_fake_bridge(token="unit-tok")
        try:
            st_bad, _, _ = http_json("GET", "/ui-tree", base_url=url, token="wrong")
            self.assertEqual(st_bad, 401)
            st_ok, _, tree = http_json("GET", "/ui-tree", base_url=url, token="unit-tok")
            self.assertEqual(st_ok, 200)
            idx, node = find_node(tree, node_id="btn_test")
            self.assertEqual(idx, 0)
            self.assertIsNotNone(node)
        finally:
            srv.shutdown()
            srv.server_close()

    def test_fake_bridge_on_ui_tree_hook_and_counter(self) -> None:
        srv, state, url = start_fake_bridge(
            token="hook-tok",
            on_ui_tree=lambda n, _s: (409, {"error": {"code": "BUSY"}}) if n == 2 else None,
        )
        try:
            st1, _, tree1 = http_json("GET", "/ui-tree", base_url=url, token="hook-tok")
            self.assertEqual(st1, 200)
            self.assertIn("nodes", tree1)
            st2, _, body2 = http_json("GET", "/ui-tree", base_url=url, token="hook-tok")
            self.assertEqual(st2, 409)
            self.assertEqual(body2["error"]["code"], "BUSY")
            st3, _, _ = http_json("GET", "/ui-tree", base_url=url, token="hook-tok")
            self.assertEqual(st3, 200)
            self.assertEqual(state.ui_tree_calls, 3)
        finally:
            srv.shutdown()
            srv.server_close()


if __name__ == "__main__":
    unittest.main()
