"""Live `texure-server` MCP stdio E2E tests against the connected Android device."""

from __future__ import annotations

import base64
import json
import tempfile
from pathlib import Path

from harness.bridge_client import find_node
from harness.mcp_client import McpClient
from harness.models import CaseSpec, E2EContext, Tier
from suites import reset_bridge_baseline


def _extract_error_text(result: dict) -> str:
    return json.dumps(result)


def case_mcp_protocol_and_tools(ctx: E2EContext) -> None:
    """Verify MCP 2025-06-18 handshake, unsupported version -32602, and 6 frozen tools."""
    with McpClient(ctx.texure_server, ctx.bridge_url, ctx.token) as mcp:
        bad = mcp.rpc(
            "initialize",
            {
                "protocolVersion": "1999-01-01",
                "capabilities": {},
                "clientInfo": {"name": "bad-ver", "version": "1.0"},
            },
        )
        assert "error" in bad and bad["error"].get("code") == -32602, f"Expected -32602 on bad version: {bad}"

        init = mcp.initialize("texure-e2e-mcp")
        assert init["result"]["protocolVersion"] == "2025-06-18", init

        tools = mcp.rpc("tools/list")["result"]["tools"]
        names = {t["name"] for t in tools}
        expected = {"device_tree", "tap", "type", "keypress", "screenshot", "wait_for"}
        assert names == expected, f"Tool drift: {names} != {expected}"
        assert all("outputSchema" in t and "annotations" in t for t in tools), tools


def case_mcp_config_and_profile(ctx: E2EContext) -> None:
    """Verify `--config` + `--profile`, `TEXURE_PROFILE` precedence, and missing-profile error resilience."""
    with tempfile.TemporaryDirectory() as tmp:
        cfg_path = Path(tmp) / "texure.toml"
        cfg_path.write_text(
            f"""
active_profile = "wrong"

[profiles.wrong]
url = "http://127.0.0.1:1"
token = "bad"

[profiles.live]
url = "{ctx.bridge_url}"
token = "{ctx.token}"
""",
            encoding="utf-8",
        )

        # CLI --profile live overrides active_profile = "wrong" AND TEXURE_PROFILE = "wrong".
        with McpClient(
            ctx.texure_server,
            None,
            None,
            extra_args=["--config", str(cfg_path), "--profile", "live"],
            extra_env={"TEXURE_PROFILE": "wrong"},
        ) as mcp:
            mcp.initialize("e2e-profile-cli")
            res = mcp.call_tool("device_tree", {"max_depth": 4})["result"]
            assert not res.get("isError", False) and len(res["structuredContent"]["nodes"]) > 0, res

        # TEXURE_PROFILE=live overrides active_profile = "wrong" when --profile is omitted.
        with McpClient(
            ctx.texure_server,
            None,
            None,
            extra_args=["--config", str(cfg_path)],
            extra_env={"TEXURE_PROFILE": "live"},
        ) as mcp:
            mcp.initialize("e2e-profile-env")
            res = mcp.call_tool("device_tree", {"max_depth": 4})["result"]
            assert not res.get("isError", False), res

        # Unknown profile returns isError=true NO_CONFIG and keeps daemon alive.
        with McpClient(ctx.texure_server, None, None, extra_args=["--config", str(cfg_path), "--profile", "missing"]) as mcp:
            mcp.initialize("e2e-profile-missing")
            err_res = mcp.call_tool("device_tree", {})["result"]
            assert err_res.get("isError") is True and "NO_CONFIG" in _extract_error_text(err_res), err_res
            tools_alive = mcp.rpc("tools/list")
            assert "result" in tools_alive, "MCP daemon died after NO_CONFIG error"


def case_mcp_tree_tap_type_keypress_wait(ctx: E2EContext) -> None:
    """Exercise device_tree filtering, rev guard, hash-only/fallback tap, type, keypress enums, wait_for."""
    reset_bridge_baseline(ctx)
    with McpClient(ctx.texure_server, ctx.bridge_url, ctx.token) as mcp:
        mcp.initialize("e2e-tools")

        shallow = mcp.call_tool("device_tree", {"max_depth": 2})["result"]
        full = mcp.call_tool("device_tree", {"max_depth": 16})["result"]
        assert not shallow.get("isError", False) and not full.get("isError", False)
        assert len(shallow["structuredContent"]["nodes"]) <= len(full["structuredContent"]["nodes"])

        subtree = mcp.call_tool("device_tree", {"subtree": "btn_test"})["result"]
        assert not subtree.get("isError", False) and subtree["structuredContent"]["nodes"][0]["id"] == "btn_test"

        sc = full["structuredContent"]
        rev1 = sc["rev"]
        idx_btn, btn_node = find_node(sc, node_id="btn_test")
        assert idx_btn is not None and btn_node and btn_node.get("hash"), f"btn_test missing: {sc['nodes'][:5]}"

        tap1 = mcp.call_tool("tap", {"node": idx_btn, "rev": rev1})["result"]
        assert not tap1.get("isError", False), tap1
        wf1 = mcp.call_tool("wait_for", {"where": "text", "value": "Clicks: 1", "timeout": 5})["result"]
        assert wf1["structuredContent"]["ok"] is True, wf1

        # Stale rev -> isError + NODE_OUTDATED (daemon stays healthy).
        stale = mcp.call_tool("tap", {"node": idx_btn, "rev": rev1})["result"]
        assert stale.get("isError") is True and "NODE_OUTDATED" in _extract_error_text(stale), stale

        # Hash fallback with wrong node index (999) + current rev.
        sc2 = mcp.call_tool("device_tree", {})["result"]["structuredContent"]
        _, btn2 = find_node(sc2, node_id="btn_test")
        assert btn2 is not None
        tap_fb = mcp.call_tool("tap", {"node": 999, "rev": sc2["rev"], "hash": btn2["hash"]})["result"]
        assert not tap_fb.get("isError", False), tap_fb
        wf2 = mcp.call_tool("wait_for", {"where": "text", "value": "Clicks: 2", "timeout": 5})["result"]
        assert wf2["structuredContent"]["ok"] is True, wf2

        # Type + all valid keypress enum values; BACK leaves Activity so restore foreground afterward.
        sc3 = mcp.call_tool("device_tree", {})["result"]["structuredContent"]
        idx_et, _ = find_node(sc3, node_id="et_input")
        assert idx_et is not None, "et_input not found"
        tp = mcp.call_tool("type", {"node": idx_et, "text": "TexureE2E!", "rev": sc3["rev"]})["result"]
        assert not tp.get("isError", False), tp
        try:
            for key in ("DEL", "TAB", "ENTER", "BACK"):
                kp = mcp.call_tool("keypress", {"key": key})["result"]
                assert not kp.get("isError", False), f"keypress {key} failed: {kp}"
        finally:
            from harness.adb import DeviceController
            import time

            DeviceController(ctx.serial, ctx.agent_device).launch_app("com.texure.sample", relaunch=False)
            time.sleep(1.5)

        bad_key = mcp.call_tool("keypress", {"key": "INVALID_KEY"})
        assert "error" in bad_key or bad_key.get("result", {}).get("isError") is True, bad_key

        # wait_for timeout -> ok=false cleanly.
        wf_to = mcp.call_tool("wait_for", {"where": "text", "value": "NEVER_MATCHES_E2E", "timeout": 2})["result"]
        assert not wf_to.get("isError", False) and wf_to["structuredContent"]["ok"] is False, wf_to


def case_mcp_screenshot_scales(ctx: E2EContext) -> None:
    """Verify float screenshot `scale` parameters return valid PNGs with proportional IHDR dimensions."""
    import struct

    with McpClient(ctx.texure_server, ctx.bridge_url, ctx.token) as mcp:
        mcp.initialize("e2e-scales")
        dims: dict[float, tuple[int, int]] = {}
        for scale in (0.25, 0.5, 1.0):
            res = mcp.call_tool("screenshot", {"scale": scale})["result"]
            assert not res.get("isError", False), res
            img_b64 = next(c["data"] for c in res["content"] if c["type"] == "image")
            png = base64.b64decode(img_b64)
            assert png[:8] == b"\x89PNG\r\n\x1a\n" and png[12:16] == b"IHDR", "Invalid PNG IHDR"
            w, h = struct.unpack("!II", png[16:24])
            assert w > 0 and h > 0, (scale, w, h)
            dims[scale] = (w, h)
        assert dims[0.25][0] < dims[0.5][0] < dims[1.0][0], f"Width did not scale across requests: {dims}"
        assert dims[0.25][1] < dims[0.5][1] < dims[1.0][1], f"Height did not scale across requests: {dims}"


CASES: list[CaseSpec] = [
    CaseSpec(
        case_id="mcp.protocol_and_tools",
        suite="mcp_e2e",
        tier=Tier.DEVICE,
        description="MCP 2025-06-18 handshake, unsupported protocol -32602, 6 frozen tools + schemas",
        features=("mcp-protocol-2025-06-18", "mcp-6-tools"),
        requires_device=True,
        fn=case_mcp_protocol_and_tools,
    ),
    CaseSpec(
        case_id="mcp.config_and_profile",
        suite="mcp_e2e",
        tier=Tier.DEVICE,
        description="CLI --config/--profile, TEXURE_PROFILE env override, missing profile NO_CONFIG resilience",
        features=("mcp-config-profiles", "error-no-config"),
        requires_device=True,
        fn=case_mcp_config_and_profile,
    ),
    CaseSpec(
        case_id="mcp.tree_tap_type_keypress_wait",
        suite="mcp_e2e",
        tier=Tier.DEVICE,
        description="device_tree filters, rev guard, hash fallback tap, type, keypress enums, wait_for/timeout",
        features=("mcp-device-tree", "mcp-tap", "mcp-type", "mcp-keypress", "mcp-wait-for", "rev-guard", "hash-fallback"),
        requires_device=True,
        fn=case_mcp_tree_tap_type_keypress_wait,
    ),
    CaseSpec(
        case_id="mcp.screenshot_scales",
        suite="mcp_e2e",
        tier=Tier.DEVICE,
        description="Float screenshot scales (0.25, 0.5, 1.0) return monotonic PNG payloads",
        features=("mcp-screenshot", "screenshot-scale"),
        requires_device=True,
        fn=case_mcp_screenshot_scales,
    ),
]
