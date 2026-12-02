"""Deterministic failure evidence bundle writer aligned with docs/runbook-device.md."""

from __future__ import annotations

import json
import re
import tempfile
from datetime import datetime, timezone
from pathlib import Path
from typing import Any, Optional


def _slugify(value: str) -> str:
    return re.sub(r"[^a-zA-Z0-9._-]+", "_", value).strip("_") or "step"


def write_evidence_bundle(
    evidence_root: Path,
    case_id: str,
    suite: str,
    error_detail: str,
    *,
    tree: Optional[dict[str, Any]] = None,
    screenshot_png: Optional[bytes] = None,
    logcat_text: Optional[str] = None,
    extra: Optional[dict[str, Any]] = None,
) -> Path:
    """Write a diagnostic bundle (`step.md`, `tree.json`, `screenshot.png`, `logcat.txt`)."""
    ts = datetime.now(timezone.utc).strftime("%Y%m%dT%H%M%SZ")
    evidence_root.mkdir(parents=True, exist_ok=True)
    bundle_dir = Path(tempfile.mkdtemp(prefix=f"e2e-{ts}-{_slugify(case_id)}-", dir=evidence_root))

    step_lines = [
        f"# E2E Failure Evidence: {suite}/{case_id}",
        "",
        f"- **Timestamp (UTC)**: {ts}",
        f"- **Suite**: `{suite}`",
        f"- **Case**: `{case_id}`",
        f"- **Detail**: {error_detail}",
    ]
    if extra:
        step_lines.append("")
        step_lines.append("## Context")
        step_lines.append("```json")
        step_lines.append(json.dumps(extra, indent=2, default=str))
        step_lines.append("```")
    (bundle_dir / "step.md").write_text("\n".join(step_lines) + "\n", encoding="utf-8")

    if tree is not None:
        (bundle_dir / "tree.json").write_text(json.dumps(tree, indent=2), encoding="utf-8")
    if screenshot_png:
        (bundle_dir / "screenshot.png").write_bytes(screenshot_png)
    if logcat_text is not None:
        (bundle_dir / "logcat.txt").write_text(logcat_text, encoding="utf-8")

    return bundle_dir
