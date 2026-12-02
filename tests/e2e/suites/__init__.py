"""Shared case execution, evidence capture, and reset fixtures for E2E suites."""

from __future__ import annotations

import time
from pathlib import Path
from typing import Callable

from harness.adb import DeviceController
from harness.bridge_client import http_json
from harness.evidence import write_evidence_bundle
from harness.models import CaseSpec, E2EContext, Status


class SkipCase(Exception):
    """Raised when a test cleanly skips due to unmet optional prerequisites."""


class BlockedCase(Exception):
    """Raised when a test documents a genuine missing production dependency or blocker."""


def reset_bridge_baseline(ctx: E2EContext) -> None:
    """Best-effort device bridge reset between test cases to guarantee isolation."""
    if not ctx.bridge_url or not ctx.token:
        return
    cleanup_calls = [
        ("DELETE", "/config/stress", None),
        ("POST", "/network/mode", {"enabled": True}),
        ("DELETE", "/network/mocks", None),
        ("DELETE", "/network/history", None),
        ("POST", "/recording/stop", {}),
        ("DELETE", "/recording", None),
        ("DELETE", "/logs", None),
    ]
    for method, path, body in cleanup_calls:
        try:
            http_json(method, path, base_url=ctx.bridge_url, token=ctx.token, body=body, timeout=5.0)
        except Exception:
            pass


def _capture_failure_evidence(ctx: E2EContext, spec: CaseSpec, detail: str) -> str:
    """Capture `tree.json`, `screenshot.png`, `logcat.txt`, and `step.md` on failure."""
    tree = None
    if ctx.bridge_url and ctx.token and spec.requires_device:
        try:
            st, _, body = http_json("GET", "/ui-tree", base_url=ctx.bridge_url, token=ctx.token, timeout=5.0)
            if st == 200 and isinstance(body, dict):
                tree = body
        except Exception:
            pass

    screenshot_png = None
    logcat_text = None
    if ctx.serial and spec.requires_device:
        dev = DeviceController(ctx.serial, ctx.agent_device)
        try:
            tmp_shot = ctx.evidence_root / f"_tmp_{spec.case_id}.png"
            raw = dev.capture_screenshot(tmp_shot)
            if raw:
                screenshot_png = raw
            if tmp_shot.exists():
                tmp_shot.unlink()
        except Exception:
            pass
        try:
            res = dev.adb("logcat", "-d", "-s", "TexureBridge:V", "AndroidRuntime:E", timeout=10)
            if res.stdout:
                lines = res.stdout.splitlines()
                logcat_text = "\n".join(lines[-250:])
        except Exception:
            pass

    bundle_dir: Path = write_evidence_bundle(
        ctx.evidence_root,
        spec.case_id,
        spec.suite,
        detail,
        tree=tree,
        screenshot_png=screenshot_png,
        logcat_text=logcat_text,
        extra={"serial": ctx.serial, "bridge_url": ctx.bridge_url},
    )
    return str(bundle_dir)


def execute_case(ctx: E2EContext, spec: CaseSpec) -> Status:
    """Run one `CaseSpec`, record status/timing, and capture evidence on failures."""
    if ctx.dry_run:
        ctx.record(spec.case_id, spec.suite, Status.SKIP, f"dry-run ({spec.description})")
        return Status.SKIP

    if spec.requires_device and not ctx.serial:
        ctx.record(spec.case_id, spec.suite, Status.SKIP, "no Android device connected")
        return Status.SKIP

    assert spec.fn is not None, f"Case {spec.case_id} has no executable function"
    start = time.monotonic()
    try:
        spec.fn(ctx)
        elapsed_ms = int((time.monotonic() - start) * 1000)
        ctx.record(spec.case_id, spec.suite, Status.PASS, spec.description, duration_ms=elapsed_ms)
        return Status.PASS
    except SkipCase as exc:
        elapsed_ms = int((time.monotonic() - start) * 1000)
        ctx.record(spec.case_id, spec.suite, Status.SKIP, str(exc), duration_ms=elapsed_ms)
        return Status.SKIP
    except BlockedCase as exc:
        elapsed_ms = int((time.monotonic() - start) * 1000)
        ctx.record(spec.case_id, spec.suite, Status.BLOCKED, str(exc), duration_ms=elapsed_ms)
        return Status.BLOCKED
    except Exception as exc:
        elapsed_ms = int((time.monotonic() - start) * 1000)
        detail = f"{type(exc).__name__}: {exc}"
        ev_dir = ""
        try:
            ev_dir = _capture_failure_evidence(ctx, spec, detail)
        except Exception as ev_exc:
            detail = f"{detail} (evidence capture failed: {type(ev_exc).__name__}: {ev_exc})"
        ctx.record(
            spec.case_id,
            spec.suite,
            Status.FAIL,
            detail,
            duration_ms=elapsed_ms,
            evidence_dir=ev_dir,
        )
        return Status.FAIL
