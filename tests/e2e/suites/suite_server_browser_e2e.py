"""Server CLI (`pair`, `--enable-tunnel`, `inspect`) and real Playwright Chromium browser E2E."""

from __future__ import annotations

import contextlib
import json
import os
import shutil
import socket
import subprocess
import time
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


CASES: list[CaseSpec] = [
    CaseSpec("server.pair_qr_cli", "server_browser_e2e", Tier.FAST, "texure-server pair renders QR + wss:// payload", ("pair-cli",), fn=case_pair_qr_cli),
    CaseSpec("server.mdns_auto_offline", "server_browser_e2e", Tier.FAST, "TEXURE_URL=auto cleanly reports OFFLINE on timeout", ("mdns-auto-offline",), fn=case_mdns_auto_offline),
    CaseSpec("server.reverse_tunnel_routing", "server_browser_e2e", Tier.FAST, "texure-server --enable-tunnel routes real MCP RPCs over /tunnel WS", ("reverse-ws-tunnel",), fn=case_reverse_tunnel_routing),
    CaseSpec("server.inspect_http_ws_and_origin", "server_browser_e2e", Tier.FAST, "Web inspector /inspect HTML, /inspect/ws, /inspect/action, and 403 origin guard", ("inspect-http-ws", "inspect-origin-403"), fn=case_inspect_http_ws_and_origin),
    CaseSpec("browser.inspect_playwright", "server_browser_e2e", Tier.BROWSER, "Playwright Chromium verification of live inspect.html DOM and canvases", ("inspect-browser-ui",), requires_browser=True, fn=case_browser_inspect_playwright),
    CaseSpec("browser.companion_vite_playwright", "server_browser_e2e", Tier.BROWSER, "Playwright Chromium verification of Companion React dashboard (QR, Controls, Logs)", ("companion-web-ui",), requires_browser=True, fn=case_browser_companion_vite_playwright),
]
