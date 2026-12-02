"""Zero-device unit tests for `tests/e2e/` runner, selection, WS framing, and evidence."""

from __future__ import annotations

import json
import sys
import tempfile
import unittest
from pathlib import Path

E2E_DIR = Path(__file__).resolve().parent
if str(E2E_DIR) not in sys.path:
    sys.path.insert(0, str(E2E_DIR))

import run_e2e  # noqa: E402
from harness.bridge_client import find_node, http_json  # noqa: E402
from harness.evidence import write_evidence_bundle  # noqa: E402
from harness.fake_bridge import start_fake_bridge  # noqa: E402
from harness.ws_client import encode_ws_frame, read_ws_frame  # noqa: E402


class TestE2EUnit(unittest.TestCase):
    """Self-tests verifying the E2E suite without requiring a connected Android device."""

    def test_select_cases_tiers(self) -> None:
        fast = run_e2e.select_cases(tier="fast")
        self.assertTrue(any(c.case_id == "fast.l0_l2_parallel_gate" for c in fast))
        self.assertFalse(any(c.requires_device for c in fast))
        self.assertFalse(any(c.requires_browser for c in fast))

        device = run_e2e.select_cases(tier="device")
        self.assertTrue(any(c.suite == "mcp_e2e" for c in device))
        self.assertTrue(any(c.suite == "bridge_e2e" for c in device))
        self.assertTrue(any(c.suite == "device_lifecycle_e2e" for c in device))

        full = run_e2e.select_cases(tier="full")
        self.assertEqual(len(full), len(run_e2e.ALL_CASES))

    def test_resolve_serial_guards(self) -> None:
        self.assertEqual(run_e2e.resolve_serial("", ["emulator-5554"]), "emulator-5554")
        self.assertEqual(run_e2e.resolve_serial("pixel-9", ["a", "b"]), "pixel-9")
        with self.assertRaises(RuntimeError):
            run_e2e.resolve_serial("", ["emulator-5554", "emulator-5556"])
        with self.assertRaises(RuntimeError):
            run_e2e.resolve_serial("", [])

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

    def test_ws_frame_roundtrip(self) -> None:
        encoded = encode_ws_frame(0x1, b'{"type":"tree_changed","rev":2}')
        offset = 0

        def read_exact(n: int) -> bytes:
            nonlocal offset
            chunk = encoded[offset : offset + n]
            offset += n
            return chunk

        decoded = read_ws_frame(read_exact)
        self.assertEqual(decoded, '{"type":"tree_changed","rev":2}')

    def test_evidence_bundle_writer(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            bundle = write_evidence_bundle(
                Path(tmp),
                "mcp.tap/test",
                "mcp_e2e",
                "boom",
                tree={"rev": 5, "nodes": []},
                screenshot_png=b"\x89PNG\r\n\x1a\n",
                logcat_text="I/TexureBridge: ok",
            )
            self.assertTrue((bundle / "step.md").exists())
            self.assertTrue((bundle / "tree.json").exists())
            self.assertTrue((bundle / "screenshot.png").exists())
            self.assertTrue((bundle / "logcat.txt").exists())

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


if __name__ == "__main__":
    unittest.main()
