"""Device setup-only ADB helpers and optional T3 `agent-device` wrapper."""

from __future__ import annotations

import os
import re
import subprocess
from pathlib import Path
from typing import Optional


def run_cmd(
    cmd: list[str],
    *,
    timeout: int = 60,
    env: Optional[dict[str, str]] = None,
    cwd: Optional[Path] = None,
) -> subprocess.CompletedProcess[str]:
    """Run a subprocess synchronously with UTF-8 output capture."""
    merged_env = os.environ.copy()
    if env:
        merged_env.update(env)
    return subprocess.run(
        cmd,
        capture_output=True,
        text=True,
        encoding="utf-8",
        errors="replace",
        timeout=timeout,
        env=merged_env,
        cwd=str(cwd) if cwd else None,
    )


def list_connected_devices() -> list[str]:
    """Return online ADB device serials."""
    proc = run_cmd(["adb", "devices"], timeout=15)
    if proc.returncode != 0:
        return []
    serials: list[str] = []
    for line in proc.stdout.splitlines()[1:]:
        parts = line.strip().split()
        if len(parts) >= 2 and parts[1] == "device":
            serials.append(parts[0])
    return serials


class DeviceController:
    """Thin device control adapter enforcing ADB setup-only + agent-device UI path."""

    def __init__(self, serial: str, agent_device_cmd: str = "") -> None:
        self.serial = serial
        self.agent_device_cmd = agent_device_cmd.strip()

    def adb(self, *args: str, timeout: int = 60) -> subprocess.CompletedProcess[str]:
        """Execute a setup-only ADB command targeting `self.serial`."""
        return run_cmd(["adb", "-s", self.serial, *args], timeout=timeout)

    def agent(self, *args: str, timeout: int = 60) -> subprocess.CompletedProcess[str]:
        """Execute an `agent-device` command when bound, falling back only where allowed."""
        if not self.agent_device_cmd:
            raise RuntimeError("No --agent-device path configured for UI/launch/record operation")
        return run_cmd([self.agent_device_cmd, *args], timeout=timeout)

    def has_agent_device(self) -> bool:
        return bool(self.agent_device_cmd)

    def install_apk(self, apk_path: Path, package: str, *, grant_notifications: bool = False) -> None:
        res = self.adb("install", "-r", str(apk_path), timeout=90)
        if res.returncode != 0:
            raise RuntimeError(f"APK install failed ({apk_path}): {res.stdout} {res.stderr}")
        if grant_notifications:
            self.adb("shell", "pm", "grant", package, "android.permission.POST_NOTIFICATIONS")

    def forward_port(self, host_port: int, device_port: int) -> None:
        res = self.adb("forward", f"tcp:{host_port}", f"tcp:{device_port}", timeout=15)
        if res.returncode != 0:
            raise RuntimeError(f"adb forward tcp:{host_port} -> tcp:{device_port} failed: {res.stderr}")

    def launch_app(self, package: str, *, relaunch: bool = True) -> None:
        if self.has_agent_device():
            args = ["open", package]
            if relaunch:
                args.append("--relaunch")
            res = self.agent(*args)
            if res.returncode != 0:
                raise RuntimeError(f"agent-device open {package} failed: {res.stdout} {res.stderr}")
            return
        if relaunch:
            self.adb("shell", "am", "force-stop", package)
        res = self.adb("shell", "monkey", "-p", package, "-c", "android.intent.category.LAUNCHER", "1")
        if res.returncode != 0:
            raise RuntimeError(f"App launch fallback failed for {package}: {res.stdout} {res.stderr}")

    def go_home(self) -> None:
        if self.has_agent_device():
            self.agent("home")
        else:
            self.adb("shell", "input", "keyevent", "KEYCODE_HOME")

    def open_deeplink(self, uri: str) -> None:
        if self.has_agent_device():
            self.agent("open", uri)
        else:
            self.adb("shell", "am", "start", "-a", "android.intent.action.VIEW", "-d", uri)

    def capture_screenshot(self, out_path: Path) -> bytes:
        out_path.parent.mkdir(parents=True, exist_ok=True)
        if self.has_agent_device():
            res = self.agent("screenshot", str(out_path))
            if res.returncode == 0 and out_path.exists():
                return out_path.read_bytes()
        raw = subprocess.run(
            ["adb", "-s", self.serial, "exec-out", "screencap", "-p"],
            capture_output=True,
            timeout=20,
        )
        if raw.returncode == 0 and raw.stdout.startswith(b"\x89PNG"):
            out_path.write_bytes(raw.stdout)
            return raw.stdout
        return b""

    def start_recording(self, out_path: Path) -> bool:
        if not self.has_agent_device():
            return False
        out_path.parent.mkdir(parents=True, exist_ok=True)
        res = self.agent("record", "start", str(out_path), "--scope", "device", "--quality", "high", "--json")
        return res.returncode == 0

    def stop_recording(self) -> bool:
        if not self.has_agent_device():
            return False
        res = self.agent("record", "stop", "--json", timeout=120)
        return res.returncode == 0

    def extract_token_from_logcat(self) -> tuple[str, str]:
        res = self.adb("logcat", "-d", "-s", "TexureBridge:I")
        matches = re.findall(r"Pairing token(?: rotated)?:\s*([A-Za-z0-9_-]+)\s*\(port", res.stdout)
        if not matches:
            raise RuntimeError(f"No pairing token in logcat:\n{res.stdout}")
        return matches[-1], res.stdout
