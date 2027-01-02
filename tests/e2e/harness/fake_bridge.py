"""In-process fake Android bridge and reverse-tunnel proxy helpers for phone-free E2E."""

from __future__ import annotations

import base64
import json
import threading
import urllib.parse
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from typing import Any, Callable, Optional

from .bridge_client import http_json
from .ws_client import WsClient

# Valid 1x1 PNG image for deterministic fake /screenshot responses.
TINY_PNG = base64.b64decode(
    "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+aW1QAAAAASUVORK5CYII="
)


class FakeBridgeState:
    """Mutable screen/tree state backing `FakeBridgeServer`."""

    def __init__(
        self,
        token: str = "e2e-fake-token",
        on_ui_tree: Optional[Callable[[int, "FakeBridgeState"], Optional[tuple[int, Any]]]] = None,
    ) -> None:
        self.token = token
        self.rev = 1
        self.clicks = 0
        self.typed = ""
        self.ui_tree_calls = 0
        self.on_ui_tree = on_ui_tree
        self.actions: list[dict[str, Any]] = []
        self.lock = threading.Lock()

    def tree(self) -> dict[str, Any]:
        with self.lock:
            return {
                "schema_version": 1,
                "rev": self.rev,
                "window": "com.texure.sample/MainActivity",
                "screen": {"w": 1080, "h": 2400},
                "nodes": [
                    {
                        "index": 0,
                        "cls": "android.widget.Button",
                        "id": "btn_test",
                        "text": f"Clicks: {self.clicks}",
                        "bounds": [40, 200, 440, 320],
                        "clickable": True,
                        "editable": False,
                        "hash": f"h_btn_{self.clicks}",
                    },
                    {
                        "index": 1,
                        "cls": "android.widget.EditText",
                        "id": "et_input",
                        "text": self.typed,
                        "bounds": [40, 360, 1040, 480],
                        "clickable": True,
                        "editable": True,
                        "hash": "h_et_0",
                    },
                ],
            }


def start_fake_bridge(
    token: str = "e2e-fake-token",
    on_ui_tree: Optional[Callable[[int, FakeBridgeState], Optional[tuple[int, Any]]]] = None,
) -> tuple[ThreadingHTTPServer, FakeBridgeState, str]:
    """Start an ephemeral in-process FakeBridge HTTP server for server/browser E2E."""
    state = FakeBridgeState(token=token, on_ui_tree=on_ui_tree)

    class Handler(BaseHTTPRequestHandler):
        def log_message(self, _fmt: str, *_args: object) -> None:
            return

        def _send_json(self, code: int, payload: Any) -> None:
            body = json.dumps(payload).encode("utf-8")
            self.send_response(code)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)

        def _check_auth(self) -> bool:
            auth = self.headers.get("Authorization", "")
            if auth != f"Bearer {state.token}":
                self._send_json(401, {"error": {"code": "AUTH_FAILED", "message": "Invalid bearer token"}})
                return False
            return True

        def do_GET(self) -> None:
            if not self._check_auth():
                return
            parsed = urllib.parse.urlparse(self.path)
            if parsed.path == "/ui-tree":
                with state.lock:
                    state.ui_tree_calls += 1
                    call_n = state.ui_tree_calls
                    hook = state.on_ui_tree
                if hook is not None:
                    override = hook(call_n, state)
                    if override is not None:
                        code, payload = override
                        self._send_json(code, payload)
                        return
                self._send_json(200, state.tree())
            elif parsed.path == "/screenshot":
                self.send_response(200)
                self.send_header("Content-Type", "image/png")
                self.send_header("Content-Length", str(len(TINY_PNG)))
                self.end_headers()
                self.wfile.write(TINY_PNG)
            else:
                self._send_json(404, {"error": {"code": "NOT_FOUND", "message": parsed.path}})

        def do_POST(self) -> None:
            if not self._check_auth():
                return
            length = int(self.headers.get("Content-Length", "0") or 0)
            raw = self.rfile.read(length) if length > 0 else b"{}"
            body = json.loads(raw.decode("utf-8"))
            parsed = urllib.parse.urlparse(self.path)

            with state.lock:
                if parsed.path in ("/tap", "/type"):
                    req_rev = body.get("rev")
                    if req_rev != state.rev:
                        self._send_json(
                            400,
                            {
                                "error": {
                                    "code": "NODE_OUTDATED",
                                    "message": f"Stale rev {req_rev} != {state.rev}",
                                }
                            },
                        )
                        return
                    if parsed.path == "/tap":
                        state.clicks += 1
                    else:
                        state.typed = str(body.get("text", ""))
                    state.rev += 1
                    state.actions.append({"path": parsed.path, "body": body})
                    self._send_json(200, {"ok": True, "rev": state.rev})
                    return
                if parsed.path == "/keypress":
                    state.rev += 1
                    state.actions.append({"path": parsed.path, "body": body})
                    self._send_json(200, {"ok": True, "rev": state.rev})
                    return

            self._send_json(404, {"error": {"code": "NOT_FOUND", "message": parsed.path}})

    server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
    thread = threading.Thread(target=server.serve_forever, daemon=True)
    thread.start()
    port = server.server_address[1]
    return server, state, f"http://127.0.0.1:{port}"


class TunnelProxyThread:
    """Lightweight reverse-WS tunnel client forwarding gateway RPCs to a target HTTP bridge."""

    def __init__(self, tunnel_port: int, token: str, bridge_url: str) -> None:
        self.tunnel_port = tunnel_port
        self.token = token
        self.bridge_url = bridge_url
        self.stop_event = threading.Event()
        self.ready_event = threading.Event()
        self.error: Optional[str] = None
        self.forwarded_rpcs: list[str] = []
        self._ws: Optional[WsClient] = None
        self._thread = threading.Thread(target=self._run, daemon=True)

    def start(self, timeout: float = 5.0) -> None:
        self._thread.start()
        if not self.ready_event.wait(timeout=timeout):
            raise TimeoutError(f"Tunnel proxy did not become ready: {self.error}")
        if self.error:
            raise RuntimeError(self.error)

    def _run(self) -> None:
        try:
            self._ws = WsClient(
                "127.0.0.1",
                self.tunnel_port,
                "/tunnel",
                headers={"Authorization": f"Bearer {self.token}"},
                timeout=10.0,
            )
            self._ws.send_text(json.dumps({"action": "register", "token": self.token}))
            self.ready_event.set()
            while not self.stop_event.is_set():
                try:
                    msg = self._ws.recv_text(timeout=1.0)
                except TimeoutError:
                    continue
                if msg.strip() == "tunnel.ping":
                    self._ws.send_text("tunnel.pong")
                    continue
                env = json.loads(msg)
                seq = env.get("seq")
                payload = env.get("payload") or {}
                rpc_name = payload.get("rpc")
                args = payload.get("args") or {}
                if rpc_name:
                    self.forwarded_rpcs.append(rpc_name)
                reply_payload = self._dispatch_rpc(rpc_name, args)
                self._ws.send_text(json.dumps({"v": 1, "seq": seq, "payload": reply_payload}))
        except Exception as exc:
            if not self.stop_event.is_set():
                self.error = str(exc)
            self.ready_event.set()
        finally:
            if self._ws is not None:
                self._ws.close()

    def _dispatch_rpc(self, rpc_name: Optional[str], args: dict[str, Any]) -> Any:
        if rpc_name == "device_tree":
            st, _, body = http_json("GET", "/ui-tree", base_url=self.bridge_url, token=self.token)
            return body if st == 200 else {"error": body.get("error", {"code": "BRIDGE_STOPPED"})}
        if rpc_name == "tap":
            st, _, body = http_json("POST", "/tap", base_url=self.bridge_url, token=self.token, body=args)
            return body if st == 200 else {"error": body.get("error", {"code": "BRIDGE_STOPPED"})}
        if rpc_name == "type":
            st, _, body = http_json("POST", "/type", base_url=self.bridge_url, token=self.token, body=args)
            return body if st == 200 else {"error": body.get("error", {"code": "BRIDGE_STOPPED"})}
        if rpc_name == "keypress":
            st, _, body = http_json("POST", "/keypress", base_url=self.bridge_url, token=self.token, body=args)
            return body if st == 200 else {"error": body.get("error", {"code": "BRIDGE_STOPPED"})}
        return {"error": {"code": "BAD_REQUEST", "message": f"Unsupported rpc {rpc_name}"}}

    def stop(self) -> None:
        self.stop_event.set()
        if self._ws is not None:
            self._ws.close()
        self._thread.join(timeout=3)
