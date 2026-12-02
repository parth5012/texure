"""Data models and run context shared across E2E harness modules and suites."""

from __future__ import annotations

from dataclasses import asdict, dataclass, field
from enum import Enum
from pathlib import Path
from typing import Any, Callable, Optional


class Status(str, Enum):
    """Outcome status for an E2E check."""

    PASS = "PASS"
    FAIL = "FAIL"
    SKIP = "SKIP"
    BLOCKED = "BLOCKED"


class Tier(str, Enum):
    """Execution tier aligned with docs/agent-test-loop.md (L0..L3)."""

    FAST = "fast"
    DEVICE = "device"
    BROWSER = "browser"
    FULL = "full"


@dataclass(frozen=True)
class CaseSpec:
    """Metadata describing a registered E2E test case."""

    case_id: str
    suite: str
    tier: Tier
    description: str
    features: tuple[str, ...] = ()
    requires_device: bool = False
    requires_browser: bool = False
    fn: Optional[Callable[["E2EContext"], None]] = field(default=None, repr=False, compare=False)


@dataclass
class CheckResult:
    """Recorded result for one executed E2E check."""

    name: str
    suite: str
    status: str
    detail: str = ""
    duration_ms: int = 0
    evidence_dir: str = ""

    def to_dict(self) -> dict[str, Any]:
        """Serialize to JSON-compatible dictionary."""
        return asdict(self)


@dataclass
class E2EContext:
    """Shared runtime configuration and mutable state for a test run."""

    repo_root: Path
    out_dir: Path
    evidence_root: Path
    serial: str = ""
    bridge_port: int = 8766
    device_bridge_port: int = 8765
    inspect_port: int = 8767
    agent_device: str = ""
    texure_server: Path = Path()
    texure_blackbox: Path = Path()
    sample_apk: Path = Path()
    companion_apk: Path = Path()
    record_path: Optional[Path] = None
    dry_run: bool = False
    token: str = ""
    bridge_url: str = ""
    results: list[CheckResult] = field(default_factory=list)

    def __post_init__(self) -> None:
        if self.texure_server == Path():
            suffix = ".exe" if self.is_windows else ""
            self.texure_server = self.repo_root / "target" / "debug" / f"texure-server{suffix}"
        if self.texure_blackbox == Path():
            suffix = ".exe" if self.is_windows else ""
            self.texure_blackbox = self.repo_root / "target" / "debug" / f"texure-blackbox{suffix}"
        if self.sample_apk == Path():
            self.sample_apk = (
                self.repo_root
                / "android"
                / "sample"
                / "build"
                / "outputs"
                / "apk"
                / "debug"
                / "sample-debug.apk"
            )
        if self.companion_apk == Path():
            self.companion_apk = (
                self.repo_root
                / "companion"
                / "src-tauri"
                / "gen"
                / "android"
                / "app"
                / "build"
                / "outputs"
                / "apk"
                / "debug"
                / "app-debug.apk"
            )
        if not self.bridge_url:
            self.bridge_url = f"http://127.0.0.1:{self.bridge_port}"

    @property
    def is_windows(self) -> bool:
        import sys

        return sys.platform == "win32"

    def record(
        self,
        name: str,
        suite: str,
        status: Status,
        detail: str = "",
        duration_ms: int = 0,
        evidence_dir: str = "",
    ) -> CheckResult:
        """Append and print a check result."""
        item = CheckResult(
            name=name,
            suite=suite,
            status=status.value,
            detail=detail,
            duration_ms=duration_ms,
            evidence_dir=evidence_dir,
        )
        self.results.append(item)
        print(f"[{item.status}] {item.suite}/{item.name}: {item.detail}", flush=True)
        return item
