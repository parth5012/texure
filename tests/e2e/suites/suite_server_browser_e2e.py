"""Server CLI (`pair`, `--enable-tunnel`, `inspect`) and real Playwright Chromium browser E2E."""

from __future__ import annotations

import contextlib
import json
import os
import re
import shutil
import socket
import subprocess
import tempfile
import time
import xml.etree.ElementTree as ET
from pathlib import Path
from typing import Iterator

from harness.adb import run_cmd
from harness.bridge_client import http_json, http_req
from harness.fake_bridge import TunnelProxyThread, start_fake_bridge
from harness.mcp_client import McpClient
from harness.models import CaseSpec, E2EContext, Tier
from harness.ws_client import ws_connect_and_recv
from suites import SkipCase


def _pick_free_port() -> int:
    with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as s:
        s.bind(("127.0.0.1", 0))
        return int(s.getsockname()[1])


@contextlib.contextmanager
def _target_bridge(ctx: E2EContext) -> Iterator[tuple[str, str]]:
    """Yield `(bridge_url, token)` targeting live device if attached, else ephemeral FakeBridge."""
    if ctx.serial and ctx.token:
        yield ctx.bridge_url, ctx.token
        return
    server, _state, url = start_fake_bridge(token="e2e-fake-token")
    try:
        yield url, "e2e-fake-token"
    finally:
        server.shutdown()
        server.server_close()


def case_pair_qr_cli(ctx: E2EContext) -> None:
    """Verify `texure-server pair --tunnel-url ...` outputs QR + wss:// payload."""
    res = run_cmd(
        [str(ctx.texure_server), "pair", "--tunnel-url", "wss://example.com:8766/ws"],
        env={"TEXURE_TOKEN": ctx.token or "e2e-pair-token", "TEXURE_URL": ctx.bridge_url},
        timeout=20,
    )
    assert res.returncode == 0 and "wss://example.com:8766/ws" in res.stdout, (res.returncode, res.stdout, res.stderr)


def case_mdns_auto_offline(ctx: E2EContext) -> None:
    """Verify `TEXURE_URL=auto` surfaces OFFLINE cleanly when no LAN mDNS responder answers."""
    # Use a synthetic token so a reachable LAN bridge (if any) fails with AUTH_FAILED rather than returning a tree.
    with McpClient(ctx.texure_server, "auto", "e2e-nonexistent-mdns-token") as mcp:
        mcp.initialize("e2e-mdns-auto")
        res = mcp.call_tool("device_tree", {}, timeout=20.0)["result"]
        encoded = json.dumps(res)
        if res.get("isError") is True and "AUTH_FAILED" in encoded:
            raise SkipCase("live LAN mDNS responder answered on host network; OFFLINE timeout cannot be isolated")
        assert res.get("isError") is True and "OFFLINE" in encoded, res


def case_reverse_tunnel_routing(ctx: E2EContext) -> None:
    """Prove `texure-server --enable-tunnel --tunnel-port` routes MCP RPCs over WS /tunnel."""
    tunnel_port = _pick_free_port()
    with _target_bridge(ctx) as (target_url, tok):
        # Start texure-server in tunnel-only mode (no TEXURE_URL!).
        with McpClient(
            ctx.texure_server,
            None,
            tok,
            extra_args=["--enable-tunnel", "--tunnel-port", str(tunnel_port)],
        ) as mcp:
            mcp.initialize("e2e-tunnel")
            # Retry connecting TunnelProxyThread briefly while server binds its tunnel port.
            proxy: TunnelProxyThread | None = None
            last_err: Exception | None = None
            for _ in range(15):
                try:
                    candidate = TunnelProxyThread(tunnel_port, tok, target_url)
                    candidate.start(timeout=3.0)
                    proxy = candidate
                    break
                except Exception as exc:
                    last_err = exc
                    time.sleep(0.25)
            assert proxy is not None, f"Could not attach WS tunnel proxy: {last_err}"
            try:
                # Wait briefly until TunnelServer finishes processing the register handshake.
                dt = {}
                for _ in range(15):
                    dt = mcp.call_tool("device_tree", {})["result"]
                    if not dt.get("isError", False):
                        break
                    if "NO_CONFIG" not in json.dumps(dt):
                        break
                    time.sleep(0.2)
                assert not dt.get("isError", False), dt
                sc = dt["structuredContent"]
                assert "nodes" in sc and len(sc["nodes"]) > 0, sc
                idx_btn = next((i for i, n in enumerate(sc["nodes"]) if n.get("id") == "btn_test"), 0)
                tap = mcp.call_tool("tap", {"node": idx_btn, "rev": sc["rev"]})["result"]
                assert not tap.get("isError", False), tap
                assert "device_tree" in proxy.forwarded_rpcs and "tap" in proxy.forwarded_rpcs, proxy.forwarded_rpcs
            finally:
                proxy.stop()


@contextlib.contextmanager
def _running_inspector(ctx: E2EContext, bridge_url: str, token: str) -> Iterator[int]:
    port = _pick_free_port()
    env = os.environ.copy()
    env["TEXURE_URL"] = bridge_url
    env["TEXURE_TOKEN"] = token
    proc = subprocess.Popen(
        [str(ctx.texure_server), "inspect", "--port", str(port), "--no-open"],
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        text=True,
        env=env,
    )
    try:
        ready = False
        for _ in range(20):
            try:
                st, _, raw = http_req("GET", "/inspect", base_url=f"http://127.0.0.1:{port}", timeout=2.0)
                if st == 200 and b"<html" in raw.lower():
                    ready = True
                    break
            except Exception:
                time.sleep(0.25)
        assert ready, f"Inspector on port {port} failed to become ready"
        yield port
    finally:
        if ctx.is_windows:
            run_cmd(["taskkill", "/PID", str(proc.pid), "/T", "/F"], timeout=10)
        else:
            proc.terminate()
        try:
            proc.wait(timeout=5)
        except Exception:
            proc.kill()


def case_inspect_http_ws_and_origin(ctx: E2EContext) -> None:
    """Verify /inspect HTML, /inspect/ws live frame, /inspect/action tap + stale rev, and 403 foreign origin."""
    with _target_bridge(ctx) as (bridge_url, tok):
        with _running_inspector(ctx, bridge_url, tok) as port:
            insp_url = f"http://127.0.0.1:{port}"
            ws_msg = ws_connect_and_recv("127.0.0.1", port, "/inspect/ws", headers={"Origin": insp_url})
            assert "nodes" in ws_msg or "tree" in ws_msg, ws_msg[:200]

            _, _, tree = http_json("GET", "/ui-tree", base_url=bridge_url, token=tok)
            idx_btn = next((i for i, n in enumerate(tree["nodes"]) if n.get("id") == "btn_test"), 0)

            st_ok, _, b_ok = http_json(
                "POST",
                "/inspect/action",
                base_url=insp_url,
                body={"action": "tap", "index": idx_btn, "rev": tree["rev"]},
                headers={"Origin": insp_url},
            )
            assert st_ok == 200 and b_ok.get("status") == "ok", (st_ok, b_ok)

            # Stale rev via /inspect/action returns structured error.
            st_stale, _, b_stale = http_json(
                "POST",
                "/inspect/action",
                base_url=insp_url,
                body={"action": "tap", "index": idx_btn, "rev": tree["rev"]},
                headers={"Origin": insp_url},
            )
            assert st_stale >= 400 or "error" in json.dumps(b_stale).lower(), (st_stale, b_stale)

            # Check 403 origin guard on GET (no unread POST body that can trigger Windows TCP RST).
            st_evil, _, _ = http_json(
                "GET",
                "/ui-tree",
                base_url=insp_url,
                headers={"Origin": "http://evil.example"},
            )
            assert st_evil in (400, 403), f"Expected foreign origin rejection on GET, got {st_evil}"


def case_browser_inspect_playwright(ctx: E2EContext) -> None:
    """Real Chromium Playwright verification of `inspect.html` DOM, canvas, node inspection, and tabs."""
    try:
        from playwright.sync_api import sync_playwright
    except ImportError as exc:
        raise SkipCase(f"playwright not installed: {exc}") from exc

    with _target_bridge(ctx) as (bridge_url, tok):
        with _running_inspector(ctx, bridge_url, tok) as port:
            with sync_playwright() as p:
                browser = p.chromium.launch(headless=True)
                try:
                    page = browser.new_page()
                    page.goto(f"http://127.0.0.1:{port}/inspect", wait_until="domcontentloaded")
                    page.wait_for_selector("#tree-view .tree-node", timeout=10000)
                    badge = page.text_content("#connection-badge") or ""
                    assert "Connected" in badge, f"Unexpected badge text: {badge!r}"
                    assert page.locator("#screen-canvas").count() == 1
                    assert page.locator("#overlay-canvas").count() == 1

                    page.locator("#tree-view .tree-node").first.click()
                    idx_val = (page.text_content("#detail-index") or "").strip()
                    assert idx_val != "-", f"Clicking tree node did not populate #detail-index: {idx_val!r}"

                    page.click("#tab-python")
                    code_txt = page.text_content("#code-preview") or ""
                    assert len(code_txt.strip()) > 0, "#code-preview empty after switching to Python tab"

                    page.click("#mode-drive")
                    assert page.is_visible("#drive-controls"), "#drive-controls did not become visible in drive mode"
                finally:
                    browser.close()


def case_browser_companion_vite_playwright(ctx: E2EContext) -> None:
    """Real Chromium Playwright verification of `companion/` web dashboard via Vite."""
    try:
        from playwright.sync_api import sync_playwright
    except ImportError as exc:
        raise SkipCase(f"playwright not installed: {exc}") from exc

    companion_dir = ctx.repo_root / "companion"
    vite_bin = companion_dir / "node_modules" / ".bin" / ("vite.cmd" if ctx.is_windows else "vite")
    pnpm = shutil.which("pnpm")
    if vite_bin.exists():
        base_cmd = [str(vite_bin)]
    elif pnpm:
        base_cmd = [pnpm, "dev", "--"]
    else:
        raise SkipCase("companion vite binary and pnpm both unavailable")

    port = _pick_free_port()
    proc = subprocess.Popen(
        [*base_cmd, "--host", "127.0.0.1", "--port", str(port), "--strictPort"],
        cwd=str(companion_dir),
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        text=True,
    )
    try:
        base_url = f"http://127.0.0.1:{port}"
        ready = False
        for _ in range(25):
            try:
                st, _, _ = http_req("GET", "/", base_url=base_url, timeout=1.5)
                if st == 200:
                    ready = True
                    break
            except Exception:
                time.sleep(0.25)
        assert ready, f"Vite preview failed to bind port {port}"

        with sync_playwright() as p:
            browser = p.chromium.launch(headless=True)
            try:
                page = browser.new_page()
                page.goto(base_url, wait_until="networkidle")
                page.wait_for_selector('[data-testid="mock-toolbar"]', timeout=10000)

                # Exercise QR Pairing tab + built-in fixture button -> pair success state.
                page.get_by_role("button", name="QR Pairing").click()
                page.locator('[data-testid="load-fixture-qr-btn"]').click()
                page.wait_for_selector('[data-testid="pair-success-state"]', timeout=5000)

                # Exercise Manual Controls validation error & toast feedback.
                page.get_by_role("button", name="Manual Controls").click()
                page.wait_for_selector('[data-testid="control-panel"]', timeout=5000)
                pkg_input = page.locator('[data-testid="input-package-name"]')
                pkg_input.fill("invalid package!")
                assert page.locator('[data-testid="package-validation-error"]').is_visible()
                pkg_input.fill("com.texure.sample")
                page.locator('[data-testid="btn-cold-start"]').click()
                page.wait_for_selector('[data-testid="toast-notification"]', timeout=5000)

                # Exercise Live Logs search & clear.
                page.get_by_role("button", name="Live Logs").click()
                page.wait_for_selector('[data-testid="log-viewer"]', timeout=5000)
                page.locator('[data-testid="input-log-search"]').fill("tunnel")
            finally:
                browser.close()
    finally:
        if ctx.is_windows:
            run_cmd(["taskkill", "/PID", str(proc.pid), "/T", "/F"], timeout=10)
        else:
            proc.terminate()
        try:
            proc.wait(timeout=5)
        except Exception:
            proc.kill()


@contextlib.contextmanager
def _running_blackbox_serve(
    ctx: E2EContext,
    *,
    token: str = "e2e-serve-token",
    scenario: str = "static_screen",
    bind: str = "127.0.0.1",
) -> Iterator[str]:
    """Start `texure-blackbox serve --port 0` on loopback and yield its base URL."""
    proc = subprocess.Popen(
        [
            str(ctx.texure_blackbox),
            "serve",
            "--port",
            "0",
            "--scenario",
            scenario,
            "--bind",
            bind,
            "--token",
            token,
            "--root",
            str(ctx.repo_root),
        ],
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        text=True,
    )
    try:
        assert proc.stdout is not None
        ready_line = proc.stdout.readline().strip()
        match = re.search(r"http://127\.0\.0\.1:(\d+)", ready_line)
        if not match:
            err_out = proc.stderr.read().strip() if proc.stderr else ""
            raise AssertionError(f"texure-blackbox serve failed to report loopback URL: {ready_line!r} stderr={err_out!r}")
        yield f"http://127.0.0.1:{match.group(1)}"
    finally:
        if ctx.is_windows:
            run_cmd(["taskkill", "/PID", str(proc.pid), "/T", "/F"], timeout=10)
        else:
            proc.terminate()
        try:
            proc.wait(timeout=5)
        except Exception:
            proc.kill()


def case_fake_bridge_serve_health_and_g11(ctx: E2EContext) -> None:
    """Verify `texure-blackbox serve` G11 bind refusal, bearer auth, and GET /health ok+rev."""
    tok = "e2e-serve-auth-token"

    # G11: refuse wildcard bind 0.0.0.0.
    refused = run_cmd(
        [str(ctx.texure_blackbox), "serve", "--port", "0", "--bind", "0.0.0.0", "--token", tok],
        timeout=15,
    )
    assert refused.returncode != 0, f"Expected non-zero exit for --bind 0.0.0.0, got 0 ({refused.stdout!r})"
    assert "G11" in refused.stderr, f"Expected G11 bind refusal message, got: {refused.stderr!r}"

    with _running_blackbox_serve(ctx, token=tok) as base_url:
        st_missing, _, _ = http_json("GET", "/health", base_url=base_url)
        assert st_missing == 401, f"Expected 401 without token on GET /health, got {st_missing}"

        st_wrong, _, _ = http_json("GET", "/health", base_url=base_url, token="wrong-token")
        assert st_wrong == 401, f"Expected 401 with wrong token on GET /health, got {st_wrong}"

        st_ok, _, health = http_json("GET", "/health", base_url=base_url, token=tok)
        assert st_ok == 200 and health.get("ok") is True and isinstance(health.get("rev"), int), (st_ok, health)

        st_tree, _, tree = http_json("GET", "/ui-tree", base_url=base_url, token=tok)
        assert st_tree == 200 and tree["rev"] == health["rev"], (st_tree, health, tree)

        # GET /health stays lock-free while another client holds single-flight ownership.
        st_hold, _, _ = http_json(
            "GET",
            "/ui-tree",
            base_url=base_url,
            token=tok,
            headers={"X-Texure-Client-Id": "holder-a"},
        )
        assert st_hold == 200, st_hold
        st_health_locked, _, health_locked = http_json(
            "GET",
            "/health",
            base_url=base_url,
            token=tok,
            headers={"X-Texure-Client-Id": "probe-b"},
        )
        assert st_health_locked == 200 and health_locked.get("ok") is True, (st_health_locked, health_locked)


def case_yaml_flow_export_replay(ctx: E2EContext) -> None:
    """Smoke-test `texure-blackbox record` YAML export and `replay --target mcp-fake` round-trip."""
    tok = "e2e-yaml-flow-token"
    client_id = "texure-blackbox-record"
    with _running_blackbox_serve(ctx, token=tok, scenario="static_screen") as base_url:
        with tempfile.TemporaryDirectory() as tmp:
            yaml_path = Path(tmp) / "smoke.yaml"
            codemode_path = Path(tmp) / "smoke.codemode.ts"
            report_path = Path(tmp) / "replay_report.json"

            rec_proc = subprocess.Popen(
                [
                    str(ctx.texure_blackbox),
                    "record",
                    "--url",
                    base_url,
                    "--token",
                    tok,
                    "--out",
                    str(yaml_path),
                ],
                stdin=subprocess.PIPE,
                stdout=subprocess.PIPE,
                stderr=subprocess.PIPE,
                text=True,
            )
            try:
                assert rec_proc.stdout is not None and rec_proc.stdin is not None
                ready = False
                lines: list[str] = []
                for _ in range(10):
                    line = rec_proc.stdout.readline()
                    if not line:
                        break
                    lines.append(line.strip())
                    if "press Enter to stop recording" in line:
                        ready = True
                        break
                assert ready, f"record did not reach prompt: {lines!r} stderr={rec_proc.stderr.read() if rec_proc.stderr else ''!r}"

                st_tree, _, tree = http_json(
                    "GET",
                    "/ui-tree",
                    base_url=base_url,
                    token=tok,
                    headers={"X-Texure-Client-Id": client_id},
                )
                assert st_tree == 200, (st_tree, tree)

                st_tap, _, tap_body = http_json(
                    "POST",
                    "/tap",
                    base_url=base_url,
                    token=tok,
                    body={"node": 0, "rev": tree["rev"]},
                    headers={"X-Texure-Client-Id": client_id},
                )
                assert st_tap == 200, (st_tap, tap_body)

                rec_proc.stdin.write("\n")
                rec_proc.stdin.flush()
                rec_rc = rec_proc.wait(timeout=10)
                if rec_rc != 0:
                    err = rec_proc.stderr.read() if rec_proc.stderr else ""
                    raise AssertionError(f"texure-blackbox record exited {rec_rc}: {err}")
            finally:
                if rec_proc.poll() is None:
                    rec_proc.kill()
                    rec_proc.wait(timeout=5)

            assert yaml_path.is_file(), f"Missing exported YAML at {yaml_path}"
            yaml_text = yaml_path.read_text(encoding="utf-8")
            assert "schema_version: 1" in yaml_text and "steps:" in yaml_text and '"tap"' in yaml_text, yaml_text
            assert codemode_path.is_file(), f"Missing codemode script at {codemode_path}"

            replay = run_cmd(
                [
                    str(ctx.texure_blackbox),
                    "replay",
                    "--scenario",
                    str(yaml_path),
                    "--target",
                    "mcp-fake",
                    "--report",
                    str(report_path),
                ],
                timeout=30,
            )
            assert replay.returncode == 0, f"replay exited {replay.returncode}: {replay.stdout}\n{replay.stderr}"
            report = json.loads(report_path.read_text(encoding="utf-8"))
            assert report.get("pass_rate") == 1.0 and report.get("passed", 0) >= 2, report


def case_blackbox_jobs_and_junit(ctx: E2EContext) -> None:
    """Verify `texure-blackbox --target mcp-fake --jobs {1,4} --junit` emits valid, deterministic XML."""
    scenarios_dir = ctx.repo_root / "tests" / "blackbox" / "scenarios"
    with tempfile.TemporaryDirectory() as tmp:
        tmp_dir = Path(tmp)
        junit_1 = tmp_dir / "jobs_1.xml"
        junit_4 = tmp_dir / "jobs_4.xml"
        history_1 = tmp_dir / "history_1.db"
        history_4 = tmp_dir / "history_4.db"

        def _run_blackbox(jobs: int, junit_path: Path, history_path: Path) -> ET.Element:
            res = run_cmd(
                [
                    str(ctx.texure_blackbox),
                    "--target",
                    "mcp-fake",
                    "--jobs",
                    str(jobs),
                    "--junit",
                    str(junit_path),
                    "--scenarios-dir",
                    str(scenarios_dir),
                    "--root",
                    str(ctx.repo_root),
                    "--history-db",
                    str(history_path),
                ],
                timeout=120,
                cwd=ctx.repo_root,
            )
            assert res.returncode == 0, f"jobs={jobs} exited {res.returncode}:\n{res.stdout}\n{res.stderr}"
            assert junit_path.is_file(), f"Missing JUnit XML for jobs={jobs} at {junit_path}"
            root = ET.parse(junit_path).getroot()
            assert root.tag == "testsuites", f"Expected <testsuites> root for jobs={jobs}, got <{root.tag}>"
            return root

        root_1 = _run_blackbox(1, junit_1, history_1)
        root_4 = _run_blackbox(4, junit_4, history_4)

        tests_1 = int(root_1.attrib["tests"])
        tests_4 = int(root_4.attrib["tests"])
        assert tests_1 > 0, f"Expected >0 tests in JUnit XML, got {tests_1}"
        assert tests_1 == tests_4, f"Test count mismatch: jobs=1 has {tests_1}, jobs=4 has {tests_4}"
        assert int(root_1.attrib["failures"]) == 0 and int(root_4.attrib["failures"]) == 0, (
            root_1.attrib,
            root_4.attrib,
        )

        suite_1 = root_1.find("testsuite")
        suite_4 = root_4.find("testsuite")
        assert suite_1 is not None and suite_4 is not None, "Missing <testsuite> element"
        assert int(suite_1.attrib["tests"]) == tests_1 and int(suite_4.attrib["tests"]) == tests_4

        order_1 = [(tc.attrib.get("classname"), tc.attrib.get("name")) for tc in suite_1.findall("testcase")]
        order_4 = [(tc.attrib.get("classname"), tc.attrib.get("name")) for tc in suite_4.findall("testcase")]
        assert len(order_1) == tests_1 and len(order_4) == tests_4, (len(order_1), len(order_4), tests_1)
        assert order_1 == order_4, f"Non-deterministic testcase ordering between jobs=1 and jobs=4:\n1={order_1}\n4={order_4}"


def case_observer_header_and_last_crash(ctx: E2EContext) -> None:
    """Verify `X-Texure-Observer: inspect` lock-free parity and `GET /last-crash` auth/schema contract.

    FakeBridge (`crates/texure-blackbox/src/fake_bridge.rs`) matches `BridgeServer.isInspectorObserverRead`
    (GET /ui-tree and GET /screenshot with `X-Texure-Observer: inspect`, case-insensitive) and returns the
    standard 404 NOT_FOUND envelope on `GET /last-crash` when no crash bundle exists (200 crash bundles are
    produced only on Android devices via `suite_device_lifecycle_e2e.py`).
    """
    tok = "e2e-observer-crash-token"
    png_magic = b"\x89PNG\r\n\x1a\n"
    with _running_blackbox_serve(ctx, token=tok) as base_url:
        # 1. Observer reads do not acquire single-flight ownership.
        st_obs_tree, _, obs_tree = http_json(
            "GET",
            "/ui-tree",
            base_url=base_url,
            token=tok,
            headers={"X-Texure-Client-Id": "observer-a", "X-Texure-Observer": "inspect"},
        )
        assert st_obs_tree == 200 and isinstance(obs_tree.get("nodes"), list), (st_obs_tree, obs_tree)

        st_obs_shot, _, obs_shot = http_req(
            "GET",
            "/screenshot",
            base_url=base_url,
            token=tok,
            headers={"X-Texure-Client-Id": "observer-a", "X-Texure-Observer": "inspect"},
        )
        assert st_obs_shot == 200 and obs_shot.startswith(png_magic), (st_obs_shot, obs_shot[:16])

        # 2. A distinct non-observer client acquires ownership cleanly.
        st_owner, _, owner_tree = http_json(
            "GET",
            "/ui-tree",
            base_url=base_url,
            token=tok,
            headers={"X-Texure-Client-Id": "owner-b"},
        )
        assert st_owner == 200 and isinstance(owner_tree.get("nodes"), list), (st_owner, owner_tree)

        # 3. Observer reads still succeed (case-insensitive) without stealing ownership.
        st_obs_locked, _, obs_locked = http_json(
            "GET",
            "/ui-tree",
            base_url=base_url,
            token=tok,
            headers={"X-Texure-Client-Id": "observer-c", "X-Texure-Observer": "inspect"},
        )
        assert st_obs_locked == 200 and isinstance(obs_locked.get("nodes"), list), (st_obs_locked, obs_locked)

        st_shot_locked, _, shot_locked = http_req(
            "GET",
            "/screenshot",
            base_url=base_url,
            token=tok,
            headers={"X-Texure-Client-Id": "observer-c", "X-Texure-Observer": "INSPECT"},
        )
        assert st_shot_locked == 200 and shot_locked.startswith(png_magic), (st_shot_locked, shot_locked[:16])

        # Non-observer and non-inspect values are still blocked by owner-b's lock.
        st_busy, _, busy_body = http_json(
            "GET",
            "/ui-tree",
            base_url=base_url,
            token=tok,
            headers={"X-Texure-Client-Id": "observer-c"},
        )
        assert st_busy == 409 and busy_body["error"]["code"] == "BUSY" and busy_body["error"]["owner"] == "owner-b", (
            st_busy,
            busy_body,
        )

        st_non_inspect, _, non_inspect_body = http_json(
            "GET",
            "/ui-tree",
            base_url=base_url,
            token=tok,
            headers={"X-Texure-Client-Id": "observer-c", "X-Texure-Observer": "wait_for"},
        )
        assert (
            st_non_inspect == 409
            and non_inspect_body["error"]["code"] == "BUSY"
            and non_inspect_body["error"]["owner"] == "owner-b"
        ), (st_non_inspect, non_inspect_body)

        # owner-b still owns the single-flight lock.
        st_owner_still, _, _ = http_json(
            "GET",
            "/ui-tree",
            base_url=base_url,
            token=tok,
            headers={"X-Texure-Client-Id": "owner-b"},
        )
        assert st_owner_still == 200, st_owner_still

        # 4. GET /last-crash enforces bearer auth, single-flight scoping, and standard 404 envelope schema.
        st_unauth, _, unauth_body = http_json("GET", "/last-crash", base_url=base_url)
        assert st_unauth == 401 and unauth_body["error"]["code"] == "AUTH_FAILED", (st_unauth, unauth_body)
        assert isinstance(unauth_body["error"].get("message"), str), unauth_body

        st_bad_tok, _, bad_tok_body = http_json("GET", "/last-crash", base_url=base_url, token="wrong-token")
        assert st_bad_tok == 401 and bad_tok_body["error"]["code"] == "AUTH_FAILED", (st_bad_tok, bad_tok_body)

        # Observer header does not bypass single-flight on non-observer routes like /last-crash.
        st_crash_obs_busy, _, crash_obs_body = http_json(
            "GET",
            "/last-crash",
            base_url=base_url,
            token=tok,
            headers={"X-Texure-Client-Id": "observer-c", "X-Texure-Observer": "inspect"},
        )
        assert st_crash_obs_busy == 409 and crash_obs_body["error"]["code"] == "BUSY", (
            st_crash_obs_busy,
            crash_obs_body,
        )

        # Authorized owner receives the documented 404 error envelope when no crash bundle exists.
        st_crash, _, crash_body = http_json(
            "GET",
            "/last-crash",
            base_url=base_url,
            token=tok,
            headers={"X-Texure-Client-Id": "owner-b"},
        )
        assert st_crash == 404, (st_crash, crash_body)
        err = crash_body.get("error")
        assert isinstance(err, dict), crash_body
        assert err.get("code") == "NOT_FOUND" and err.get("message") == "no crash bundle available", crash_body


CASES: list[CaseSpec] = [
    CaseSpec("server.fake_bridge_serve_health_and_g11", "server_browser_e2e", Tier.FAST, "texure-blackbox serve loopback auth, GET /health ok+rev, and G11 bind refusal", ("fake-bridge-serve", "health-route", "g11-bind-guard"), fn=case_fake_bridge_serve_health_and_g11),
    CaseSpec("server.yaml_flow_export_replay", "server_browser_e2e", Tier.FAST, "texure-blackbox record YAML export and replay --target mcp-fake round-trip smoke", ("yaml-flow-export", "yaml-flow-replay"), fn=case_yaml_flow_export_replay),
    CaseSpec("server.blackbox_jobs_and_junit", "server_browser_e2e", Tier.FAST, "texure-blackbox --target mcp-fake --jobs {1,4} --junit emits valid XML with deterministic ordering", ("blackbox-jobs", "blackbox-junit"), fn=case_blackbox_jobs_and_junit),
    CaseSpec("server.observer_header_and_last_crash", "server_browser_e2e", Tier.FAST, "X-Texure-Observer lock-free bypass parity and GET /last-crash auth/schema contract", ("observer-header", "last-crash-contract"), fn=case_observer_header_and_last_crash),
    CaseSpec("server.pair_qr_cli", "server_browser_e2e", Tier.FAST, "texure-server pair renders QR + wss:// payload", ("pair-cli",), fn=case_pair_qr_cli),
    CaseSpec("server.mdns_auto_offline", "server_browser_e2e", Tier.FAST, "TEXURE_URL=auto cleanly reports OFFLINE on timeout", ("mdns-auto-offline",), fn=case_mdns_auto_offline),
    CaseSpec("server.reverse_tunnel_routing", "server_browser_e2e", Tier.FAST, "texure-server --enable-tunnel routes real MCP RPCs over /tunnel WS", ("reverse-ws-tunnel",), fn=case_reverse_tunnel_routing),
    CaseSpec("server.inspect_http_ws_and_origin", "server_browser_e2e", Tier.FAST, "Web inspector /inspect HTML, /inspect/ws, /inspect/action, and 403 origin guard", ("inspect-http-ws", "inspect-origin-403"), fn=case_inspect_http_ws_and_origin),
    CaseSpec("browser.inspect_playwright", "server_browser_e2e", Tier.BROWSER, "Playwright Chromium verification of live inspect.html DOM and canvases", ("inspect-browser-ui",), requires_browser=True, fn=case_browser_inspect_playwright),
    CaseSpec("browser.companion_vite_playwright", "server_browser_e2e", Tier.BROWSER, "Playwright Chromium verification of Companion React dashboard (QR, Controls, Logs)", ("companion-web-ui",), requires_browser=True, fn=case_browser_companion_vite_playwright),
]
