"""Subprocess JSON-RPC stdio client for driving live `texure-server` MCP sessions."""

from __future__ import annotations

import json
import os
import queue
import subprocess
import threading
import time
from pathlib import Path
from typing import Any, Optional


class McpClient:
    """Line-delimited JSON-RPC client over `texure-server` stdin/stdout with timeouts."""

    def __init__(
        self,
        server_bin: Path | str,
        url: Optional[str],
        token: Optional[str],
        *,
        extra_args: Optional[list[str]] = None,
        extra_env: Optional[dict[str, str]] = None,
    ) -> None:
        env = os.environ.copy()
        for key in ("TEXURE_URL", "TEXURE_TOKEN", "TEXURE_TIMEOUT", "TEXURE_CONFIG", "TEXURE_PROFILE"):
            env.pop(key, None)
        if url is not None:
            env["TEXURE_URL"] = url
        if token is not None:
            env["TEXURE_TOKEN"] = token
        if extra_env:
            env.update(extra_env)

        cmd = [str(server_bin), *(extra_args or [])]
        self.proc = subprocess.Popen(
            cmd,
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
            encoding="utf-8",
            bufsize=1,
            env=env,
        )
        self.next_id = 1
        self._stdout_q: queue.Queue[Optional[str]] = queue.Queue()
        self._stderr_lines: list[str] = []
        threading.Thread(target=self._read_stdout, daemon=True).start()
        threading.Thread(target=self._read_stderr, daemon=True).start()

    def _read_stdout(self) -> None:
        assert self.proc.stdout is not None
        for line in self.proc.stdout:
            self._stdout_q.put(line)
        self._stdout_q.put(None)

    def _read_stderr(self) -> None:
        assert self.proc.stderr is not None
        for line in self.proc.stderr:
            self._stderr_lines.append(line.rstrip())

    def rpc(self, method: str, params: Optional[dict[str, Any]] = None, timeout: float = 15.0) -> dict[str, Any]:
        """Send a JSON-RPC request and wait up to `timeout`s for the matching response ID."""
        if self.proc.stdin is None:
            raise RuntimeError("MCP stdin stream unavailable")
        req_id = self.next_id
        self.next_id += 1
        msg: dict[str, Any] = {"jsonrpc": "2.0", "id": req_id, "method": method}
        if params is not None:
            msg["params"] = params
        self.proc.stdin.write(json.dumps(msg) + "\n")
        self.proc.stdin.flush()

        deadline = time.time() + timeout
        while True:
            remaining = deadline - time.time()
            if remaining <= 0:
                raise TimeoutError(f"texure-server timed out on {method} (stderr={self.stderr_tail()})")
            try:
                line = self._stdout_q.get(timeout=remaining)
            except queue.Empty as exc:
                raise TimeoutError(f"texure-server timed out on {method} (stderr={self.stderr_tail()})") from exc
            if line is None:
                raise RuntimeError(f"texure-server EOF on {method}: {self.stderr_tail()}")
            stripped = line.strip()
            if not stripped:
                continue
            resp = json.loads(stripped)
            if resp.get("id") == req_id:
                return resp

    def notify(self, method: str, params: Optional[dict[str, Any]] = None) -> None:
        """Send a JSON-RPC notification."""
        if self.proc.stdin is None:
            raise RuntimeError("MCP stdin stream unavailable")
        msg: dict[str, Any] = {"jsonrpc": "2.0", "method": method}
        if params is not None:
            msg["params"] = params
        self.proc.stdin.write(json.dumps(msg) + "\n")
        self.proc.stdin.flush()

    def initialize(self, client_name: str = "texure-e2e") -> dict[str, Any]:
        """Perform standard MCP 2025-06-18 initialize + notifications/initialized handshake."""
        resp = self.rpc(
            "initialize",
            {
                "protocolVersion": "2025-06-18",
                "capabilities": {},
                "clientInfo": {"name": client_name, "version": "1.0"},
            },
        )
        self.notify("notifications/initialized")
        return resp

    def call_tool(self, name: str, arguments: Optional[dict[str, Any]] = None, timeout: float = 20.0) -> dict[str, Any]:
        """Invoke a named MCP tool."""
        return self.rpc("tools/call", {"name": name, "arguments": arguments or {}}, timeout=timeout)

    def stderr_tail(self, limit: int = 10) -> str:
        return " | ".join(self._stderr_lines[-limit:])

    def close(self) -> None:
        """Close stdin and terminate the server child process cleanly."""
        try:
            if self.proc.stdin:
                self.proc.stdin.close()
        except Exception:
            pass
        try:
            self.proc.terminate()
            self.proc.wait(timeout=5)
        except Exception:
            self.proc.kill()

    def __enter__(self) -> "McpClient":
        return self

    def __exit__(self, *_args: object) -> None:
        self.close()
