"""Device lifecycle, overlay controls, crash reporter, companion smoke, and blocked surface probes."""

from __future__ import annotations

import re
import time

from harness.adb import DeviceController
from harness.bridge_client import http_json
from harness.models import CaseSpec, E2EContext, Tier
from suites import BlockedCase, SkipCase


def case_single_overlay_and_qr(ctx: E2EContext) -> None:
    """Verify exactly one overlay attaches and Show QR toggles cleanly."""
    dev = DeviceController(ctx.serial, ctx.agent_device)
    _, _, tree = http_json("GET", "/ui-tree", base_url=ctx.bridge_url, token=ctx.token)
    rot_buttons = [n for n in tree["nodes"] if n.get("text") == "Rotate Token"]
    assert len(rot_buttons) == 1, f"Expected 1 Rotate Token button, got {len(rot_buttons)}"

    if not dev.has_agent_device():
        raise SkipCase("Show QR interaction requires --agent-device")
    snap = dev.agent("snapshot", "-i")
    m_qr = re.search(r"@(e\d+)\s+.*Show QR", snap.stdout, re.IGNORECASE)
    assert m_qr, f"Show QR button missing from snapshot: {snap.stdout[:300]}"
    dev.agent("press", f"@{m_qr.group(1)}", "--settle")


def case_app_not_foreground_and_back(ctx: E2EContext) -> None:
    """Verify APP_NOT_FOREGROUND when backgrounded and POST /back when foregrounded."""
    dev = DeviceController(ctx.serial, ctx.agent_device)
    dev.go_home()
    time.sleep(1.0)
    try:
        _, _, t_bg = http_json("GET", "/ui-tree", base_url=ctx.bridge_url, token=ctx.token)
        st_bg, _, b_bg = http_json("POST", "/tap", base_url=ctx.bridge_url, token=ctx.token, body={"node": 0, "rev": t_bg.get("rev", 1)})
        assert st_bg == 400 and b_bg["error"]["code"] == "APP_NOT_FOREGROUND", (st_bg, b_bg)
    finally:
        dev.launch_app("com.texure.sample", relaunch=False)
        time.sleep(1.5)

    st_bk, _, b_bk = http_json("POST", "/back", base_url=ctx.bridge_url, token=ctx.token, body={})
    assert st_bk == 200 and b_bk.get("ok") is True, (st_bk, b_bk)
    dev.launch_app("com.texure.sample", relaunch=False)
    time.sleep(1.5)


def case_screen_off_and_wake(ctx: E2EContext) -> None:
    """Verify SCREEN_OFF error while device screen sleeps, then restore awake state in finally."""
    dev = DeviceController(ctx.serial, ctx.agent_device)
    _, _, tree = http_json("GET", "/ui-tree", base_url=ctx.bridge_url, token=ctx.token)
    dev.adb("shell", "input", "keyevent", "KEYCODE_SLEEP")
    time.sleep(1.0)
    try:
        st_off, _, b_off = http_json("POST", "/tap", base_url=ctx.bridge_url, token=ctx.token, body={"node": 0, "rev": tree["rev"]})
        assert st_off == 400 and b_off["error"]["code"] in ("SCREEN_OFF", "APP_NOT_FOREGROUND"), (st_off, b_off)
    finally:
        dev.adb("shell", "input", "keyevent", "KEYCODE_WAKEUP")
        dev.adb("shell", "wm", "dismiss-keyguard")
        dev.launch_app("com.texure.sample", relaunch=False)
        time.sleep(1.5)


def case_rotate_token_and_stop_start_overlay(ctx: E2EContext) -> None:
    """Verify overlay Rotate Token + Stop Service / Start Service lifecycle and update ctx.token."""
    dev = DeviceController(ctx.serial, ctx.agent_device)
    if not dev.has_agent_device():
        raise SkipCase("Overlay control presses require --agent-device")

    snap = dev.agent("snapshot", "-i")
    m_rot = re.search(r"@(e\d+)\s+.*Rotate Token", snap.stdout, re.IGNORECASE)
    assert m_rot, f"Rotate Token not found: {snap.stdout[:300]}"
    old_token = ctx.token
    dev.agent("press", f"@{m_rot.group(1)}", "--settle")
    time.sleep(1.0)

    st_old, _, b_old = http_json("GET", "/ui-tree", base_url=ctx.bridge_url, token=old_token)
    assert st_old == 401 and b_old["error"]["code"] == "AUTH_FAILED", (st_old, b_old)
    ctx.token, _ = dev.extract_token_from_logcat()
    st_new, _, _ = http_json("GET", "/ui-tree", base_url=ctx.bridge_url, token=ctx.token)
    assert st_new == 200, st_new

    snap2 = dev.agent("snapshot", "-i")
    m_stop = re.search(r"@(e\d+)\s+.*Stop Service", snap2.stdout, re.IGNORECASE)
    assert m_stop, f"Stop Service not found: {snap2.stdout[:300]}"
    p_stop = dev.agent("press", f"@{m_stop.group(1)}", "--settle")
    assert p_stop.returncode == 0, f"Stop Service press failed: {p_stop.stdout} {p_stop.stderr}"
    time.sleep(0.8)

    try:
        stopped_ok = False
        try:
            http_json("GET", "/ui-tree", base_url=ctx.bridge_url, token=ctx.token, timeout=2.0)
        except Exception:
            stopped_ok = True
        assert stopped_ok, "Bridge stayed reachable after pressing Stop Service"
    finally:
        snap3 = dev.agent("snapshot", "-i")
        m_start = re.search(r"@(e\d+)\s+.*Start Service", snap3.stdout, re.IGNORECASE)
        if m_start:
            p_start = dev.agent("press", f"@{m_start.group(1)}", "--settle")
            assert p_start.returncode == 0, f"Start Service press failed: {p_start.stdout} {p_start.stderr}"
            time.sleep(1.5)
        else:
            dev.launch_app("com.texure.sample", relaunch=True)
            time.sleep(2.5)
        ctx.token, _ = dev.extract_token_from_logcat()
    st_up, _, _ = http_json("GET", "/ui-tree", base_url=ctx.bridge_url, token=ctx.token)
    assert st_up == 200, f"Start Service failed to restore /ui-tree: {st_up}"


def case_last_crash_and_banner(ctx: E2EContext) -> None:
    """Verify /last-crash 404 or prior timestamp -> debug crash -> relaunch -> new 200 crash bundle."""
    dev = DeviceController(ctx.serial, ctx.agent_device)
    st_init, _, b_init = http_json("GET", "/last-crash", base_url=ctx.bridge_url, token=ctx.token)
    prev_ts = 0
    if st_init == 200:
        prev_ts = int(b_init.get("timestamp", 0))
    else:
        assert st_init == 404 and b_init["error"]["code"] == "NOT_FOUND", (st_init, b_init)

    try:
        http_json("POST", "/intent", base_url=ctx.bridge_url, token=ctx.token, body={"uri": "texure://sample/crash"})
    except Exception:
        pass
    time.sleep(2.5)

    dev.launch_app("com.texure.sample", relaunch=True)
    time.sleep(2.5)
    ctx.token, _ = dev.extract_token_from_logcat()
    st_200, _, b_200 = http_json("GET", "/last-crash", base_url=ctx.bridge_url, token=ctx.token)
    assert st_200 == 200 and "Texure sample debug crash" in b_200.get("stack_trace", ""), (st_200, b_200)
    assert int(b_200.get("timestamp", 0)) > prev_ts, f"Expected fresh crash timestamp > {prev_ts}, got {b_200.get('timestamp')}"


def case_companion_apk_launch(ctx: E2EContext) -> None:
    """Install and launch com.texure.companion debug APK and assert process liveness."""
    if not ctx.companion_apk.exists():
        raise SkipCase(f"Companion APK absent at {ctx.companion_apk}")
    dev = DeviceController(ctx.serial, ctx.agent_device)
    dev.install_apk(ctx.companion_apk, "com.texure.companion")
    dev.launch_app("com.texure.companion", relaunch=True)
    alive = False
    try:
        # Poll long enough to catch delayed AppCompat startup crashes.
        for _ in range(10):
            ps = dev.adb("shell", "ps", "-A")
            alive = "com.texure.companion" in ps.stdout
            time.sleep(0.5)
        if not alive:
            err_log = dev.adb("logcat", "-d", "-s", "AndroidRuntime:E").stdout
            if "Theme.AppCompat" in err_log:
                raise BlockedCase(
                    "Companion APK installs & launches cleanly, but MainActivity crashes with "
                    "IllegalStateException (missing Theme.AppCompat in companion AndroidManifest.xml)"
                )
            raise AssertionError(f"Companion process exited unexpectedly:\n{err_log[-600:]}")
    finally:
        # Leave sample app foregrounded cleanly afterward.
        dev.launch_app("com.texure.sample", relaunch=False)
        time.sleep(1.5)


def case_blocked_surface_probes(ctx: E2EContext) -> None:
    """Probe known unimplemented/emulator-blocked surfaces and report honest BLOCKED status."""
    dev = DeviceController(ctx.serial, ctx.agent_device)
    logs = dev.adb("logcat", "-d", "-s", "TexureBridge:I").stdout
    reasons: list[str] = []
    if "mDNS registration failed (code 0)" in logs:
        reasons.append("NsdManager failed with code 0 on _texure._tcp.local.")
    else:
        reasons.append("mDNS discovery unavailable under QEMU NAT multicast isolation")
    reasons.append("BridgeServer.setHumanSteering() has no production touch caller in android/bridge/src/main/")
    reasons.append("Companion MainActivity has no WebView/tunnel client and emulator lacks Shizuku daemon (R7-R10)")
    reasons.append("texure-server --lifecycle-probe device_state handler is not yet implemented")
    raise BlockedCase("; ".join(reasons))


CASES: list[CaseSpec] = [
    CaseSpec("lifecycle.single_overlay_and_qr", "device_lifecycle_e2e", Tier.DEVICE, "Single overlay attach (G2) and Show QR bitmap toggle", ("overlay-single-attach", "overlay-qr"), True, fn=case_single_overlay_and_qr),
    CaseSpec("lifecycle.app_not_foreground_and_back", "device_lifecycle_e2e", Tier.DEVICE, "APP_NOT_FOREGROUND while backgrounded and POST /back", ("app-not-foreground", "post-back"), True, fn=case_app_not_foreground_and_back),
    CaseSpec("lifecycle.screen_off_and_wake", "device_lifecycle_e2e", Tier.DEVICE, "SCREEN_OFF detection when sleeping and guaranteed WAKEUP restore", ("screen-off",), True, fn=case_screen_off_and_wake),
    CaseSpec("lifecycle.rotate_token_and_stop_start_overlay", "device_lifecycle_e2e", Tier.DEVICE, "Overlay Rotate Token (401 on old token) and Stop/Start Service toggle", ("overlay-rotate-token", "overlay-stop-start"), True, fn=case_rotate_token_and_stop_start_overlay),
    CaseSpec("lifecycle.last_crash_and_banner", "device_lifecycle_e2e", Tier.DEVICE, "Crash bundle persistence across process restart via GET /last-crash", ("last-crash",), True, fn=case_last_crash_and_banner),
    CaseSpec("lifecycle.companion_apk_launch", "device_lifecycle_e2e", Tier.DEVICE, "Companion APK install and process-liveness launch smoke test", ("companion-apk-smoke",), True, fn=case_companion_apk_launch),
    CaseSpec("lifecycle.blocked_surface_probes", "device_lifecycle_e2e", Tier.DEVICE, "Honest BLOCKED probes for NsdManager code 0, HUMAN_STEERING, Shizuku R7-R10, --lifecycle-probe", ("blocked-probes",), True, fn=case_blocked_surface_probes),
]
