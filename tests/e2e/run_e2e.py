"""Unified CLI runner for the Texure end-to-end verification suite."""

from __future__ import annotations

import argparse
import json
import re
import sys
import time
from pathlib import Path
from typing import Iterable

_XML_ILLEGAL_CTRL_RE = re.compile(r"[\x00-\x08\x0b\x0c\x0e-\x1f]")

E2E_DIR = Path(__file__).resolve().parent
REPO_ROOT = E2E_DIR.parent.parent
if str(E2E_DIR) not in sys.path:
    sys.path.insert(0, str(E2E_DIR))

from harness.adb import DeviceController, list_connected_devices  # noqa: E402
from harness.bridge_client import http_json  # noqa: E402
from harness.models import CaseSpec, CheckResult, E2EContext, Status, Tier  # noqa: E402
from suites import execute_case  # noqa: E402
from suites.suite_bridge_e2e import CASES as BRIDGE_CASES  # noqa: E402
from suites.suite_device_lifecycle_e2e import CASES as LIFECYCLE_CASES  # noqa: E402
from suites.suite_fast_l0_l2 import CASES as FAST_CASES  # noqa: E402
from suites.suite_mcp_e2e import CASES as MCP_CASES  # noqa: E402
from suites.suite_server_browser_e2e import CASES as SERVER_BROWSER_CASES  # noqa: E402

ALL_CASES: list[CaseSpec] = [
    *FAST_CASES,
    *MCP_CASES,
    *BRIDGE_CASES,
    *SERVER_BROWSER_CASES,
    *LIFECYCLE_CASES,
]


def select_cases(
    *,
    tier: str,
    suites: Iterable[str] = (),
    with_browser: bool = False,
) -> list[CaseSpec]:
    """Filter registered `CaseSpec` entries by `--tier`, `--suite`, and `--with-browser`."""
    known_suites = {c.suite for c in ALL_CASES}
    suite_filter = {s.strip() for s in suites if s.strip()}
    unknown = sorted(suite_filter - known_suites)
    if unknown:
        raise ValueError(f"Unknown --suite name(s): {', '.join(unknown)}. Valid: {', '.join(sorted(known_suites))}")

    selected: list[CaseSpec] = []
    for spec in ALL_CASES:
        if suite_filter:
            if spec.suite in suite_filter:
                selected.append(spec)
            continue
        if tier == "fast":
            if spec.tier == Tier.FAST or (with_browser and spec.tier == Tier.BROWSER):
                selected.append(spec)
        elif tier == "browser":
            if spec.tier == Tier.BROWSER:
                selected.append(spec)
        elif tier == "device":
            if spec.tier == Tier.DEVICE or spec.suite == "server_browser_e2e":
                if spec.tier == Tier.BROWSER and not with_browser:
                    continue
                selected.append(spec)
        elif tier == "full":
            selected.append(spec)
    return selected


def resolve_serial(requested_serial: str, devices: list[str]) -> str:
    """Resolve target ADB serial safely, returning empty string when no device is attached."""
    if requested_serial.strip():
        return requested_serial.strip()
    if len(devices) == 1:
        return devices[0]
    if len(devices) > 1:
        raise RuntimeError(
            f"Multiple ADB devices attached ({devices}); pass --serial <id> to prevent targeting wrong device"
        )
    return ""


def setup_device_session(ctx: E2EContext, *, skip_install: bool) -> None:
    """Install sample APK (unless skipped), forward bridge port, launch app, and load pairing token."""
    dev = DeviceController(ctx.serial, ctx.agent_device)
    if not skip_install:
        if not ctx.sample_apk.exists():
            raise RuntimeError(f"Sample debug APK missing: {ctx.sample_apk}")
        dev.install_apk(ctx.sample_apk, "com.texure.sample", grant_notifications=True)
    else:
        dev.adb("shell", "pm", "grant", "com.texure.sample", "android.permission.POST_NOTIFICATIONS")

    dev.adb("logcat", "-c")
    dev.forward_port(ctx.bridge_port, ctx.device_bridge_port)
    dev.launch_app("com.texure.sample", relaunch=True)
    time.sleep(3.0)

    token, _ = dev.extract_token_from_logcat()
    ctx.token = token

    ready = False
    for _ in range(15):
        try:
            st, _, data = http_json("GET", "/ui-tree", base_url=ctx.bridge_url, token=ctx.token, timeout=2.0)
            if st == 200 and isinstance(data, dict) and "nodes" in data:
                ready = True
                break
        except Exception:
            time.sleep(0.4)
    if not ready:
        raise RuntimeError(f"Bridge /ui-tree unreachable at {ctx.bridge_url} after launch")


def build_summary(ctx: E2EContext) -> dict[str, object]:
    """Build structured JSON summary report from recorded results."""
    return {
        "total": len(ctx.results),
        "passed": sum(1 for r in ctx.results if r.status == Status.PASS.value),
        "failed": sum(1 for r in ctx.results if r.status == Status.FAIL.value),
        "skipped": sum(1 for r in ctx.results if r.status == Status.SKIP.value),
        "blocked": sum(1 for r in ctx.results if r.status == Status.BLOCKED.value),
        "results": [r.to_dict() for r in ctx.results],
    }


def _escape_xml(raw: str) -> str:
    """Escape XML special characters and strip XML 1.0 illegal control characters."""
    cleaned = _XML_ILLEGAL_CTRL_RE.sub("", raw)
    return (
        cleaned.replace("&", "&amp;")
        .replace("<", "&lt;")
        .replace(">", "&gt;")
        .replace('"', "&quot;")
        .replace("'", "&apos;")
    )


def _format_duration_secs(duration_ms: int) -> str:
    return f"{duration_ms / 1000.0:.3f}"


def render_junit_xml(ctx: E2EContext) -> str:
    """Render recorded `E2EContext` results as a UTF-8 JUnit XML document."""
    grouped: dict[str, list[CheckResult]] = {}
    for res in ctx.results:
        grouped.setdefault(res.suite, []).append(res)

    total = len(ctx.results)
    failures = sum(1 for r in ctx.results if r.status.lower() == "fail")
    skipped = sum(1 for r in ctx.results if r.status.lower() not in ("pass", "fail"))
    total_ms = sum(r.duration_ms for r in ctx.results)

    lines: list[str] = [
        '<?xml version="1.0" encoding="UTF-8"?>',
        (
            f'<testsuites tests="{total}" failures="{failures}" errors="0" '
            f'skipped="{skipped}" time="{_format_duration_secs(total_ms)}">'
        ),
    ]
    for suite_name, suite_results in grouped.items():
        s_total = len(suite_results)
        s_failures = sum(1 for r in suite_results if r.status.lower() == "fail")
        s_skipped = sum(1 for r in suite_results if r.status.lower() not in ("pass", "fail"))
        s_ms = sum(r.duration_ms for r in suite_results)
        esc_suite = _escape_xml(suite_name)
        lines.append(
            f'  <testsuite name="{esc_suite}" tests="{s_total}" failures="{s_failures}" '
            f'errors="0" skipped="{s_skipped}" time="{_format_duration_secs(s_ms)}">'
        )
        for r in suite_results:
            esc_name = _escape_xml(r.name)
            t_str = _format_duration_secs(r.duration_ms)
            status_lower = r.status.lower()
            if status_lower == "pass":
                lines.append(f'    <testcase classname="{esc_suite}" name="{esc_name}" time="{t_str}" />')
            elif status_lower == "fail":
                reason = r.detail or "test failed"
                msg = _escape_xml(reason)
                body = f"{reason}\nevidence: {r.evidence_dir}" if r.evidence_dir else reason
                lines.append(f'    <testcase classname="{esc_suite}" name="{esc_name}" time="{t_str}">')
                lines.append(f'      <failure type="AssertionError" message="{msg}">{_escape_xml(body)}</failure>')
                lines.append("    </testcase>")
            else:
                skip_type = _escape_xml(status_lower)
                msg = _escape_xml(r.detail or status_lower)
                lines.append(f'    <testcase classname="{esc_suite}" name="{esc_name}" time="{t_str}">')
                lines.append(f'      <skipped type="{skip_type}" message="{msg}" />')
                lines.append("    </testcase>")
        lines.append("  </testsuite>")
    lines.append("</testsuites>")
    return "\n".join(lines) + "\n"


def write_junit_xml(path: Path, ctx: E2EContext) -> None:
    """Write recorded `E2EContext` results as JUnit XML, creating parent directories."""
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(render_junit_xml(ctx), encoding="utf-8")


def parse_args(argv: list[str] | None = None) -> argparse.Namespace:
    parser = argparse.ArgumentParser(description="Texure End-to-End Test Runner")
    parser.add_argument("--tier", choices=("fast", "browser", "device", "full"), default="fast")
    parser.add_argument("--suite", action="append", default=[], help="Specific suite name(s) to run")
    parser.add_argument("--with-browser", action="store_true", help="Include Playwright browser cases in fast/device tiers")
    parser.add_argument("--serial", default="", help="Target ADB device serial")
    parser.add_argument("--port", type=int, default=8766, help="Host forwarded port for device bridge (default: 8766)")
    parser.add_argument("--agent-device", default="", help="Path to T3 agent-device wrapper binary")
    parser.add_argument("--record", default="", help="Optional MP4 path to record device run via agent-device")
    parser.add_argument("--skip-install", action="store_true", help="Skip APK reinstall during device setup")
    parser.add_argument("--out-dir", default=str(REPO_ROOT / ".tmp" / "e2e-out"), help="Output directory")
    parser.add_argument("--evidence-dir", default=str(REPO_ROOT / ".tmp" / "evidence"), help="Evidence bundle root")
    parser.add_argument("--report", default="", help="Explicit JSON report output path")
    parser.add_argument("--junit", default="", help="Optional JUnit XML report output path")
    parser.add_argument("--dry-run", action="store_true", help="Validate selection without executing checks")
    parser.add_argument("--list", action="store_true", help="Print selected test cases as JSON and exit")
    parser.add_argument("--fail-fast", action="store_true", help="Stop immediately on first FAIL")
    parser.add_argument("--strict-blocked", action="store_true", help="Treat BLOCKED cases as non-zero exit")
    return parser.parse_args(argv)


def main(argv: list[str] | None = None) -> int:
    args = parse_args(argv)
    if args.record and not args.agent_device.strip():
        print("Error: --record requires --agent-device to be configured", file=sys.stderr)
        return 2
    try:
        cases = select_cases(tier=args.tier, suites=args.suite, with_browser=args.with_browser)
    except ValueError as exc:
        print(f"Error: {exc}", file=sys.stderr)
        return 2

    if args.list:
        payload = [
            {
                "case_id": c.case_id,
                "suite": c.suite,
                "tier": c.tier.value,
                "requires_device": c.requires_device,
                "requires_browser": c.requires_browser,
                "features": list(c.features),
                "description": c.description,
            }
            for c in cases
        ]
        print(json.dumps(payload, indent=2))
        return 0

    out_dir = Path(args.out_dir)
    out_dir.mkdir(parents=True, exist_ok=True)
    evidence_dir = Path(args.evidence_dir)
    evidence_dir.mkdir(parents=True, exist_ok=True)

    ctx = E2EContext(
        repo_root=REPO_ROOT,
        out_dir=out_dir,
        evidence_root=evidence_dir,
        serial=args.serial,
        bridge_port=args.port,
        agent_device=args.agent_device,
        record_path=Path(args.record) if args.record else None,
        dry_run=args.dry_run,
    )

    needs_device = (not args.dry_run) and any(c.requires_device for c in cases)
    recording_started = False
    dev: DeviceController | None = None

    junit_write_failed = False
    try:
        if needs_device:
            ctx.serial = resolve_serial(args.serial, list_connected_devices())
            if ctx.serial:
                dev = DeviceController(ctx.serial, ctx.agent_device)
                if ctx.record_path and dev.has_agent_device():
                    recording_started = dev.start_recording(ctx.record_path)
                setup_device_session(ctx, skip_install=args.skip_install)

        for spec in cases:
            status = execute_case(ctx, spec)
            if args.fail_fast and status == Status.FAIL:
                break
    finally:
        if recording_started and dev is not None:
            dev.stop_recording()
        if dev is not None:
            try:
                dev.adb("forward", "--remove", f"tcp:{ctx.bridge_port}")
            except Exception:
                pass
        summary = build_summary(ctx)
        report_path = Path(args.report) if args.report else (out_dir / "report.json")
        report_path.parent.mkdir(parents=True, exist_ok=True)
        report_path.write_text(json.dumps(summary, indent=2), encoding="utf-8")
        if args.junit:
            try:
                write_junit_xml(Path(args.junit), ctx)
            except OSError as exc:
                print(f"Error writing JUnit XML to {args.junit}: {exc}", file=sys.stderr)
                junit_write_failed = True

    print(json.dumps({k: v for k, v in summary.items() if k != "results"}, indent=2))
    if int(summary["failed"]) > 0 or junit_write_failed:
        return 1
    if args.strict_blocked and int(summary["blocked"]) > 0:
        return 2
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
