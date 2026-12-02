"""Direct HTTP / WebSocket bridge contract E2E suite (auth, UI, ASM network, DB/state, stress, record)."""

from __future__ import annotations

import json
import time

from harness.adb import DeviceController, run_cmd
from harness.bridge_client import find_node, http_json, http_req
from harness.models import CaseSpec, E2EContext, Tier
from harness.ws_client import ws_connect_and_recv
from suites import SkipCase, reset_bridge_baseline


def _discover_non_loopback_ip(dev: DeviceController) -> str:
    """Discover a usable non-loopback IPv4 on the connected Android device."""
    import re

    out = dev.adb("shell", "ip", "-f", "inet", "addr", "show", timeout=10).stdout
    for match in re.findall(r"\binet\s+(\d+\.\d+\.\d+\.\d+)/", out):
        if not match.startswith("127."):
            return match
    return ""


def case_auth_and_single_flight_busy(ctx: E2EContext) -> None:
    """Verify 401 AUTH_FAILED, 409 BUSY without losing 127.0.0.1 lock, and exempt routes."""
    st_bad, _, b_bad = http_json("GET", "/ui-tree", base_url=ctx.bridge_url, token="wrong-token")
    assert st_bad == 401 and b_bad["error"]["code"] == "AUTH_FAILED", (st_bad, b_bad)

    # Acquire activeOwner as 127.0.0.1 FIRST so contender requests never poison follow-up suites for 60s.
    st_owner, _, owner_tree = http_json("GET", "/ui-tree", base_url=ctx.bridge_url, token=ctx.token)
    assert st_owner == 200 and len(owner_tree.get("nodes", [])) > 0, (st_owner, owner_tree)

    # NanoHTTPD overwrites remote-addr with the TCP socket IP, so connect from the device's non-loopback IP.
    dev = DeviceController(ctx.serial, ctx.agent_device)
    contender_ip = _discover_non_loopback_ip(dev)
    if not contender_ip:
        raise SkipCase("no non-loopback device IPv4 found for second-client 409 BUSY probe")

    busy_cmd = (
        f"printf 'GET /ui-tree HTTP/1.1\\r\\nHost: {contender_ip}:{ctx.device_bridge_port}\\r\\n"
        f"Authorization: Bearer {ctx.token}\\r\\nConnection: close\\r\\n\\r\\n' | "
        f"toybox nc {contender_ip} {ctx.device_bridge_port}"
    )
    p_busy = dev.adb("shell", busy_cmd, timeout=15)
    assert "409" in p_busy.stdout and "BUSY" in p_busy.stdout, (contender_ip, p_busy.returncode, p_busy.stdout, p_busy.stderr)

    # Exempt diagnostic routes stay 200 even from a different TCP client IP while lock is held.
    for exempt_path in ("/logs?limit=1", "/network/history", "/state/prefs?name=e2e", "/recording/export"):
        ex_cmd = (
            f"printf 'GET {exempt_path} HTTP/1.1\\r\\nHost: {contender_ip}:{ctx.device_bridge_port}\\r\\n"
            f"Authorization: Bearer {ctx.token}\\r\\nConnection: close\\r\\n\\r\\n' | "
            f"toybox nc {contender_ip} {ctx.device_bridge_port}"
        )
        p_ex = dev.adb("shell", ex_cmd, timeout=15)
        assert "200 OK" in p_ex.stdout, f"Expected exempt route {exempt_path} -> 200 OK from {contender_ip}, got: {p_ex.stdout}"


def case_node_guards_and_hash_only_tap(ctx: E2EContext) -> None:
    """Verify NODE_NOT_CLICKABLE, NODE_NOT_EDITABLE, NODE_NOT_FOUND, hash-only tap, and stale hash."""
    reset_bridge_baseline(ctx)
    _, _, tree = http_json("GET", "/ui-tree", base_url=ctx.bridge_url, token=ctx.token)
    rev = tree["rev"]
    idx_title, _ = find_node(tree, node_id="tv_title")
    idx_btn, btn_node = find_node(tree, node_id="btn_test")
    assert idx_title is not None and idx_btn is not None and btn_node is not None

    st_nc, _, b_nc = http_json("POST", "/tap", base_url=ctx.bridge_url, token=ctx.token, body={"node": idx_title, "rev": rev})
    assert st_nc == 400 and b_nc["error"]["code"] == "NODE_NOT_CLICKABLE", (st_nc, b_nc)

    st_ne, _, b_ne = http_json("POST", "/type", base_url=ctx.bridge_url, token=ctx.token, body={"node": idx_btn, "text": "x", "rev": rev})
    assert st_ne == 400 and b_ne["error"]["code"] == "NODE_NOT_EDITABLE", (st_ne, b_ne)

    st_nf, _, b_nf = http_json("GET", "/ui-tree?subtree=no_such_node_e2e", base_url=ctx.bridge_url, token=ctx.token)
    assert st_nf == 400 and b_nf["error"]["code"] == "NODE_NOT_FOUND", (st_nf, b_nf)

    # Hash-only POST /tap (index omitted).
    st_ho, _, b_ho = http_json(
        "POST",
        "/tap",
        base_url=ctx.bridge_url,
        token=ctx.token,
        body={"hash": btn_node["hash"], "rev": rev},
    )
    assert st_ho == 200 and b_ho.get("ok") is True, (st_ho, b_ho)

    # Stale rev/hash after UI mutation -> NODE_OUTDATED.
    _, _, tree2 = http_json("GET", "/ui-tree", base_url=ctx.bridge_url, token=ctx.token)
    st_sh, _, b_sh = http_json(
        "POST",
        "/tap",
        base_url=ctx.bridge_url,
        token=ctx.token,
        body={"hash": "stale_hash_e2e", "rev": tree2["rev"]},
    )
    assert st_sh == 400 and b_sh["error"]["code"] in ("NODE_OUTDATED", "NODE_NOT_FOUND"), (st_sh, b_sh)


def case_screenshot_region_and_clamping(ctx: E2EContext) -> None:
    """Verify valid region crop, OOB viewport clamp, and malformed/non-positive region 400s."""
    st_ok, _, raw_ok = http_req("GET", "/screenshot?region=0,0,120,120&scale=0.5", base_url=ctx.bridge_url, token=ctx.token)
    assert st_ok == 200 and raw_ok[:4] == b"\x89PNG", st_ok

    st_clamp, _, raw_clamp = http_req("GET", "/screenshot?region=0,0,99999,99999", base_url=ctx.bridge_url, token=ctx.token)
    assert st_clamp == 200 and raw_clamp[:4] == b"\x89PNG", st_clamp

    for bad_q in ("region=bad", "region=0,0,-10,20", "region=0,0,10,0"):
        st_b, _, b_b = http_json("GET", f"/screenshot?{bad_q}", base_url=ctx.bridge_url, token=ctx.token)
        assert st_b == 400 and b_b["error"]["code"] == "BAD_REQUEST", (bad_q, st_b, b_b)


def case_tag_and_ws_tree_changed(ctx: E2EContext) -> None:
    """Verify POST /tag, descendant/self hash rotation, WS tree_changed frame, and validation."""
    _, _, tree = http_json("GET", "/ui-tree", base_url=ctx.bridge_url, token=ctx.token)
    rev = tree["rev"]
    idx_status, status_node = find_node(tree, node_id="tv_status")
    assert idx_status is not None and status_node is not None
    old_hash = status_node["hash"]

    # Negative tag validation
    st_blank, _, b_blank = http_json(
        "POST", "/tag", base_url=ctx.bridge_url, token=ctx.token, body={"target": {"index": idx_status, "rev": rev}, "tag": "   "}
    )
    assert st_blank == 400 and b_blank["error"]["code"] == "BAD_REQUEST", (st_blank, b_blank)

    st_long, _, b_long = http_json(
        "POST", "/tag", base_url=ctx.bridge_url, token=ctx.token, body={"target": {"index": idx_status, "rev": rev}, "tag": "x" * 257}
    )
    assert st_long == 400 and b_long["error"]["code"] == "BAD_REQUEST", (st_long, b_long)

    ws_msg = ws_connect_and_recv(
        "127.0.0.1",
        ctx.bridge_port,
        "/ws",
        headers={"Authorization": f"Bearer {ctx.token}"},
        trigger_fn=lambda: http_json(
            "POST",
            "/tag",
            base_url=ctx.bridge_url,
            token=ctx.token,
            body={"target": {"index": idx_status, "rev": rev}, "tag": "e2e_dyn_tag"},
        ),
    )
    ws_data = json.loads(ws_msg)
    assert ws_data.get("type") == "tree_changed", ws_data

    st_sub, _, sub_tree = http_json("GET", "/ui-tree?subtree=e2e_dyn_tag", base_url=ctx.bridge_url, token=ctx.token)
    assert st_sub == 200 and sub_tree["nodes"][0]["id"] == "e2e_dyn_tag", sub_tree
    assert sub_tree["nodes"][0]["hash"] != old_hash, "Hash did not rotate after /tag"

    # Stale rev on /tag -> NODE_OUTDATED.
    st_stale, _, b_stale = http_json(
        "POST", "/tag", base_url=ctx.bridge_url, token=ctx.token, body={"target": {"index": idx_status, "rev": rev}, "tag": "stale"}
    )
    assert st_stale == 400 and b_stale["error"]["code"] == "NODE_OUTDATED", (st_stale, b_stale)


def case_network_asm_mocks_and_history(ctx: E2EContext) -> None:
    """Verify in-app OkHttp ASM injection, X-Mock-Source, times exhaustion, validation, history, mode."""
    reset_bridge_baseline(ctx)
    try:
        # Invalid mock validation
        st_bad_d, _, _ = http_json(
            "POST",
            "/network/mocks",
            base_url=ctx.bridge_url,
            token=ctx.token,
            body={"method": "GET", "url_pattern": ".*", "delay_ms": 30001, "response": {"status": 200, "body": "ok"}},
        )
        assert st_bad_d == 400, f"Expected 400 for delay_ms > 30000, got {st_bad_d}"

        # Register mock matching MainActivity btn_network call (times=1 for exhaustion check).
        st_mk, _, b_mk = http_json(
            "POST",
            "/network/mocks",
            base_url=ctx.bridge_url,
            token=ctx.token,
            body={
                "method": "GET",
                "url_pattern": r"^https://api\.example\.com/ping$",
                "response": {"status": 200, "headers": {"Content-Type": "application/json"}, "body": '{"mocked":true}'},
                "times": 1,
                "delay_ms": 20,
            },
        )
        assert st_mk == 200 and b_mk.get("ok") is True, (st_mk, b_mk)

        _, _, t_net = http_json("GET", "/ui-tree", base_url=ctx.bridge_url, token=ctx.token)
        idx_net, _ = find_node(t_net, node_id="btn_network")
        assert idx_net is not None, "btn_network missing"
        http_json("POST", "/tap", base_url=ctx.bridge_url, token=ctx.token, body={"node": idx_net, "rev": t_net["rev"]})

        seen_texure = False
        for _ in range(15):
            _, _, t_chk = http_json("GET", "/ui-tree", base_url=ctx.bridge_url, token=ctx.token)
            _, st_node = find_node(t_chk, text="Net: 200 (Texure)")
            if st_node is not None:
                seen_texure = True
                break
            time.sleep(0.25)
        assert seen_texure, "MainActivity OkHttpClient did not hit ASM Texure mock (X-Mock-Source: Texure)"

        # Second call after times=1 exhaustion must NOT receive Texure mock source (offline/real network error).
        st_ex2, _, b_ex2 = http_json(
            "POST",
            "/network/execute",
            base_url=ctx.bridge_url,
            token=ctx.token,
            body={"url": "https://api.example.com/ping", "method": "GET"},
        )
        headers_ex2 = b_ex2.get("headers") or {}
        assert headers_ex2.get("X-Mock-Source") != "Texure", f"Mock should be exhausted after times=1: {(st_ex2, b_ex2)}"

        st_hist, _, b_hist = http_json("GET", "/network/history?url_contains=api.example.com", base_url=ctx.bridge_url, token=ctx.token)
        assert st_hist == 200 and b_hist["count"] >= 1, (st_hist, b_hist)

        st_off, _, b_off = http_json("POST", "/network/mode", base_url=ctx.bridge_url, token=ctx.token, body={"enabled": False})
        assert st_off == 200 and b_off.get("enabled") is False, (st_off, b_off)
    finally:
        reset_bridge_baseline(ctx)


def case_state_prefs_db_snapshots_reset(ctx: E2EContext) -> None:
    """Verify typed prefs, DB DDL/DML/query + 400/404 errors, snapshots, and token-preserving reset."""
    reset_bridge_baseline(ctx)
    try:
        st_sp, _, b_sp = http_json(
            "POST",
            "/state/prefs",
            base_url=ctx.bridge_url,
            token=ctx.token,
            body={
                "file": "texure_e2e_prefs",
                "set": {"s": "v1", "b": True, "i": 7, "l": 9000000000, "f": 1.5, "ss": ["a", "b"]},
            },
        )
        assert st_sp == 200 and b_sp.get("ok") is True, (st_sp, b_sp)

        st_gp, _, b_gp = http_json("GET", "/state/prefs?name=texure_e2e_prefs", base_url=ctx.bridge_url, token=ctx.token)
        assert st_gp == 200 and b_gp["entries"]["s"] == "v1" and b_gp["entries"]["b"] is True, (st_gp, b_gp)

        # Remove key
        http_json("POST", "/state/prefs", base_url=ctx.bridge_url, token=ctx.token, body={"file": "texure_e2e_prefs", "remove": ["i"]})
        _, _, b_gp_rm = http_json("GET", "/state/prefs?name=texure_e2e_prefs", base_url=ctx.bridge_url, token=ctx.token)
        assert "i" not in b_gp_rm["entries"], b_gp_rm

        # DB DDL/DML + errors
        assert http_json("POST", "/state/db/exec", base_url=ctx.bridge_url, token=ctx.token, body={"db": "e2e.db", "sql": "CREATE TABLE IF NOT EXISTS items (id INTEGER PRIMARY KEY, name TEXT)"})[0] == 200
        assert http_json("POST", "/state/db/exec", base_url=ctx.bridge_url, token=ctx.token, body={"db": "e2e.db", "sql": "INSERT OR REPLACE INTO items (id, name) VALUES (?, ?)", "params": [1, "alpha"]})[0] == 200
        st_tbl, _, b_tbl = http_json("GET", "/state/db/tables?db=e2e", base_url=ctx.bridge_url, token=ctx.token)
        assert st_tbl == 200 and any(t["name"] == "items" for t in b_tbl["tables"]), (st_tbl, b_tbl)

        st_sql_err, _, b_sql_err = http_json("POST", "/state/db/query", base_url=ctx.bridge_url, token=ctx.token, body={"db": "e2e.db", "sql": "SELECT * FROM missing_tbl"})
        assert st_sql_err == 400 and b_sql_err["error"]["code"] == "SQL_ERROR", (st_sql_err, b_sql_err)

        st_db_404, _, b_db_404 = http_json("POST", "/state/db/query", base_url=ctx.bridge_url, token=ctx.token, body={"db": "no_such_e2e.db", "sql": "SELECT 1"})
        assert st_db_404 == 404 and b_db_404["error"]["code"] == "DB_NOT_FOUND", (st_db_404, b_db_404)

        st_sn_404, _, b_sn_404 = http_json("POST", "/state/snapshots/restore", base_url=ctx.bridge_url, token=ctx.token, body={"name": "missing_snap"})
        assert st_sn_404 == 404 and b_sn_404["error"]["code"] == "SNAPSHOT_NOT_FOUND", (st_sn_404, b_sn_404)

        # Snapshot save -> mutate -> restore -> verify -> /state/reset keeps token alive.
        assert http_json("POST", "/state/snapshots/save", base_url=ctx.bridge_url, token=ctx.token, body={"name": "e2e_snap"})[0] == 200
        http_json("POST", "/state/db/exec", base_url=ctx.bridge_url, token=ctx.token, body={"db": "e2e.db", "sql": "UPDATE items SET name='mutated' WHERE id=1"})
        assert http_json("POST", "/state/snapshots/restore", base_url=ctx.bridge_url, token=ctx.token, body={"name": "e2e_snap"})[0] == 200
        _, _, b_q = http_json("POST", "/state/db/query", base_url=ctx.bridge_url, token=ctx.token, body={"db": "e2e.db", "sql": "SELECT name FROM items WHERE id=1"})
        assert b_q["rows"][0]["name"] == "alpha", b_q

        st_rst, _, b_rst = http_json("POST", "/state/reset", base_url=ctx.bridge_url, token=ctx.token, body={"scope": "all"})
        assert st_rst == 200 and b_rst.get("ok") is True, (st_rst, b_rst)
        st_alive, _, _ = http_json("GET", "/ui-tree", base_url=ctx.bridge_url, token=ctx.token)
        assert st_alive == 200, "Pairing token was invalidated by /state/reset!"
    finally:
        reset_bridge_baseline(ctx)


def case_logs_filters_and_clear(ctx: E2EContext) -> None:
    """Verify /logs filtering (`level`, `tag`, `since`, `limit`) and DELETE /logs."""
    st_lg, _, b_lg = http_json("GET", "/logs?level=I&tag=Texure&since=0&limit=10", base_url=ctx.bridge_url, token=ctx.token)
    assert st_lg == 200 and "logs" in b_lg and len(b_lg["logs"]) <= 10, (st_lg, b_lg)
    st_dl, _, b_dl = http_json("DELETE", "/logs", base_url=ctx.bridge_url, token=ctx.token)
    assert st_dl == 200 and b_dl.get("cleared") is True, (st_dl, b_dl)


def case_intent_and_notifications(ctx: E2EContext) -> None:
    """Verify deep-link G6 guard, ACTIVITY_NOT_FOUND, notifications, double-delete, and revoked permission 403."""
    dev = DeviceController(ctx.serial, ctx.agent_device)
    st_cp, _, b_cp = http_json("POST", "/intent", base_url=ctx.bridge_url, token=ctx.token, body={"uri": "texure://sample/path", "package": "com.other.app"})
    assert st_cp == 400 and b_cp["error"]["code"] == "CROSS_PACKAGE_FORBIDDEN", (st_cp, b_cp)

    st_nf, _, b_nf = http_json("POST", "/intent", base_url=ctx.bridge_url, token=ctx.token, body={"uri": "no-such-scheme://unresolvable"})
    assert st_nf == 400 and b_nf["error"]["code"] == "ACTIVITY_NOT_FOUND", (st_nf, b_nf)

    st_in, _, b_in = http_json("POST", "/intent", base_url=ctx.bridge_url, token=ctx.token, body={"uri": "texure://sample/path"})
    assert st_in == 200 and b_in.get("ok") is True, (st_in, b_in)

    st_sim, _, b_sim = http_json(
        "POST",
        "/notification/simulate",
        base_url=ctx.bridge_url,
        token=ctx.token,
        body={"title": "Texure E2E", "body": "Notification check", "intent_uri": "texure://sample/path"},
    )
    assert st_sim == 200 and b_sim.get("ok") is True, (st_sim, b_sim)
    nid = b_sim["id"]

    st_del1, _, b_del1 = http_json("DELETE", f"/notification?id={nid}", base_url=ctx.bridge_url, token=ctx.token)
    assert st_del1 == 200 and b_del1.get("cancelled") is True, (st_del1, b_del1)
    st_del2, _, b_del2 = http_json("DELETE", f"/notification?id={nid}", base_url=ctx.bridge_url, token=ctx.token)
    assert st_del2 == 200 and b_del2.get("cancelled") is False, (st_del2, b_del2)

    def _relaunch_and_wait() -> None:
        dev.launch_app("com.texure.sample", relaunch=True)
        time.sleep(2.0)
        ctx.token, _ = dev.extract_token_from_logcat()
        for _ in range(15):
            try:
                st_r, _, body_r = http_json("GET", "/ui-tree", base_url=ctx.bridge_url, token=ctx.token, timeout=2.0)
                if st_r == 200 and isinstance(body_r, dict) and "nodes" in body_r:
                    return
            except Exception:
                pass
            time.sleep(0.3)
        raise AssertionError("Bridge /ui-tree did not recover after relaunch")

    # Test 403 NOTIFICATIONS_DISABLED via pm revoke (API 33+ kills process on revoke, so relaunch with revoked perm, assert 403, then restore + relaunch).
    rev = dev.adb("shell", "pm", "revoke", "com.texure.sample", "android.permission.POST_NOTIFICATIONS")
    if rev.returncode == 0:
        try:
            _relaunch_and_wait()
            st_403, _, b_403 = http_json(
                "POST",
                "/notification/simulate",
                base_url=ctx.bridge_url,
                token=ctx.token,
                body={"title": "Blocked", "body": "Should 403"},
            )
            assert st_403 == 403 and b_403["error"]["code"] == "NOTIFICATIONS_DISABLED", (st_403, b_403)
        finally:
            dev.adb("shell", "pm", "grant", "com.texure.sample", "android.permission.POST_NOTIFICATIONS")
            _relaunch_and_wait()


def case_config_stress_and_clipped(ctx: E2EContext) -> None:
    """Verify stress validation, dark/font_scale/RTL/landscape apply, clipped reporting, and cleanup."""
    st_empty, _, b_empty = http_json("POST", "/config/stress", base_url=ctx.bridge_url, token=ctx.token, body={})
    assert st_empty == 400 and b_empty["error"]["code"] == "BAD_REQUEST", (st_empty, b_empty)

    st_oob, _, b_oob = http_json("POST", "/config/stress", base_url=ctx.bridge_url, token=ctx.token, body={"font_scale": 0.2})
    assert st_oob == 400 and b_oob["error"]["code"] == "BAD_REQUEST", (st_oob, b_oob)

    try:
        st_cs, _, b_cs = http_json(
            "POST",
            "/config/stress",
            base_url=ctx.bridge_url,
            token=ctx.token,
            body={"font_scale": 1.8, "dark_mode": True, "locale": "ar-AE", "orientation": "LANDSCAPE"},
        )
        assert st_cs == 200 and b_cs.get("ok") is True, (st_cs, b_cs)
        time.sleep(2.5)
        st_t, _, tree = http_json("GET", "/ui-tree", base_url=ctx.bridge_url, token=ctx.token)
        assert st_t == 200 and len(tree.get("nodes", [])) > 0, (st_t, tree)
        assert any("clipped" in n for n in tree["nodes"]), f"clipped field missing on stressed text nodes: {tree['nodes'][:5]}"
    finally:
        http_json("DELETE", "/config/stress", base_url=ctx.bridge_url, token=ctx.token)
        time.sleep(2.0)


def case_recording_and_blackbox_replay(ctx: E2EContext) -> None:
    """Verify recording synthetic exclusion, optional human capture, and texure-blackbox replay --target http."""
    reset_bridge_baseline(ctx)
    try:
        st_rs, _, b_rs = http_json("POST", "/recording/start", base_url=ctx.bridge_url, token=ctx.token, body={})
        assert st_rs == 200 and b_rs.get("recording") is True, (st_rs, b_rs)
        _, _, t_rec = http_json("GET", "/ui-tree", base_url=ctx.bridge_url, token=ctx.token)
        idx_btn, _ = find_node(t_rec, node_id="btn_test")
        assert idx_btn is not None
        http_json("POST", "/tap", base_url=ctx.bridge_url, token=ctx.token, body={"node": idx_btn, "rev": t_rec["rev"]})
        _, _, exp = http_json("GET", "/recording/export", base_url=ctx.bridge_url, token=ctx.token)
        assert exp["count"] == 0, f"Synthetic tap leaked into recording: {exp}"
        http_json("POST", "/recording/stop", base_url=ctx.bridge_url, token=ctx.token, body={})
        http_json("DELETE", "/recording", base_url=ctx.bridge_url, token=ctx.token)

        rec_json = ctx.out_dir / "recorded_live_e2e.json"
        p_rec = run_cmd(
            [str(ctx.texure_blackbox), "record", "--url", ctx.bridge_url, "--token", ctx.token, "--duration-secs", "2", "--out", str(rec_json)],
            timeout=30,
        )
        assert p_rec.returncode == 0 and rec_json.exists(), (p_rec.returncode, p_rec.stdout, p_rec.stderr)
        p_rep = run_cmd(
            [str(ctx.texure_blackbox), "replay", "--scenario", str(rec_json), "--target", "http", "--url", ctx.bridge_url, "--token", ctx.token],
            timeout=30,
        )
        assert p_rep.returncode == 0, (p_rep.returncode, p_rep.stdout, p_rep.stderr)
    finally:
        reset_bridge_baseline(ctx)


CASES: list[CaseSpec] = [
    CaseSpec("bridge.auth_and_single_flight_busy", "bridge_e2e", Tier.DEVICE, "401 AUTH_FAILED, 409 BUSY contender isolation, exempt route checks", ("auth-failed", "single-flight-busy"), True, fn=case_auth_and_single_flight_busy),
    CaseSpec("bridge.node_guards_and_hash_only_tap", "bridge_e2e", Tier.DEVICE, "NODE_NOT_CLICKABLE/EDITABLE/FOUND, hash-only tap, stale hash guard", ("node-guards", "hash-only-tap"), True, fn=case_node_guards_and_hash_only_tap),
    CaseSpec("bridge.screenshot_region_and_clamping", "bridge_e2e", Tier.DEVICE, "Region crop PNG, viewport clamp, malformed/non-positive region 400s", ("screenshot-region",), True, fn=case_screenshot_region_and_clamping),
    CaseSpec("bridge.tag_and_ws_tree_changed", "bridge_e2e", Tier.DEVICE, "POST /tag, hash rotation, WS tree_changed frame, validation errors", ("tag", "ws-tree-changed"), True, fn=case_tag_and_ws_tree_changed),
    CaseSpec("bridge.network_asm_mocks_and_history", "bridge_e2e", Tier.DEVICE, "AGP ASM OkHttp mock on btn_network, X-Mock-Source, times=1 exhaustion, history, mode", ("asm-okhttp", "network-mocks", "network-history"), True, fn=case_network_asm_mocks_and_history),
    CaseSpec("bridge.state_prefs_db_snapshots_reset", "bridge_e2e", Tier.DEVICE, "Typed prefs, DB DDL/DML/query + 400/404s, snapshot save/restore, token-preserving reset", ("state-prefs", "state-db", "state-snapshots", "state-reset"), True, fn=case_state_prefs_db_snapshots_reset),
    CaseSpec("bridge.logs_filters_and_clear", "bridge_e2e", Tier.DEVICE, "GET /logs filters (level, tag, since, limit) and DELETE /logs", ("logs",), True, fn=case_logs_filters_and_clear),
    CaseSpec("bridge.intent_and_notifications", "bridge_e2e", Tier.DEVICE, "CROSS_PACKAGE_FORBIDDEN, ACTIVITY_NOT_FOUND, notification simulate/cancel, 403 revoked check", ("intent-g6", "notifications"), True, fn=case_intent_and_notifications),
    CaseSpec("bridge.config_stress_and_clipped", "bridge_e2e", Tier.DEVICE, "dark_mode/font_scale/ar-AE/LANDSCAPE stress, clipped reporting, invalid bounds, cleanup", ("config-stress", "clipped"), True, fn=case_config_stress_and_clipped),
    CaseSpec("bridge.recording_and_blackbox_replay", "bridge_e2e", Tier.DEVICE, "Recording synthetic exclusion and texure-blackbox record + replay --target http", ("recording", "blackbox-replay-http"), True, fn=case_recording_and_blackbox_replay),
]
