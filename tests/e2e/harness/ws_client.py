"""Minimal RFC 6455 WebSocket client using Python standard library."""

from __future__ import annotations

import base64
import os
import socket
import struct
import time
from typing import Callable, Optional


def encode_ws_frame(opcode: int, payload: bytes) -> bytes:
    """Encode a masked RFC 6455 client frame."""
    header = bytearray([0x80 | (opcode & 0x0F)])
    length = len(payload)
    if length < 126:
        header.append(0x80 | length)
    elif length <= 0xFFFF:
        header.append(0x80 | 126)
        header.extend(struct.pack("!H", length))
    else:
        header.append(0x80 | 127)
        header.extend(struct.pack("!Q", length))
    mask = os.urandom(4)
    masked_payload = bytes(payload[i] ^ mask[i % 4] for i in range(length))
    return bytes(header) + mask + masked_payload


def read_ws_raw_frame(read_exact: Callable[[int], bytes]) -> tuple[int, bytes]:
    """Read one RFC 6455 frame and return `(opcode, unmasked_payload)`."""
    b1, b2 = read_exact(2)
    opcode = b1 & 0x0F
    masked = (b2 & 0x80) != 0
    length = b2 & 0x7F
    if length == 126:
        length = struct.unpack("!H", read_exact(2))[0]
    elif length == 127:
        length = struct.unpack("!Q", read_exact(8))[0]
    mask = read_exact(4) if masked else b""
    payload = bytearray(read_exact(length))
    if masked:
        for i in range(length):
            payload[i] ^= mask[i % 4]
    return opcode, bytes(payload)


def read_ws_frame(read_exact: Callable[[int], bytes]) -> Optional[str]:
    """Read one RFC 6455 frame; return UTF-8 text payload or None on control frame."""
    opcode, payload = read_ws_raw_frame(read_exact)
    if opcode == 0x8:
        raise RuntimeError("WS connection closed by peer")
    if opcode in (0x9, 0xA):
        return None
    if opcode == 0x1:
        return payload.decode("utf-8", errors="replace")
    return None


class WsClient:
    """Bidirectional stdlib WebSocket client supporting text and ping/pong frames."""

    def __init__(
        self,
        host: str,
        port: int,
        path: str,
        *,
        headers: Optional[dict[str, str]] = None,
        timeout: float = 5.0,
    ) -> None:
        key = base64.b64encode(os.urandom(16)).decode("ascii")
        self.sock = socket.create_connection((host, port), timeout=timeout)
        self.sock.settimeout(timeout)
        self._buf = b""
        req_lines = [
            f"GET {path} HTTP/1.1",
            f"Host: {host}:{port}",
            "Upgrade: websocket",
            "Connection: Upgrade",
            f"Sec-WebSocket-Key: {key}",
            "Sec-WebSocket-Version: 13",
        ]
        for hdr_k, hdr_v in (headers or {}).items():
            req_lines.append(f"{hdr_k}: {hdr_v}")
        self.sock.sendall(("\r\n".join(req_lines) + "\r\n\r\n").encode("utf-8"))

        while b"\r\n\r\n" not in self._buf:
            chunk = self.sock.recv(4096)
            if not chunk:
                self.close()
                raise RuntimeError("WS handshake closed early")
            self._buf += chunk
        header_end = self._buf.index(b"\r\n\r\n") + 4
        status_line = self._buf[:header_end].decode("utf-8", errors="replace").splitlines()[0]
        if "101" not in status_line:
            self.close()
            raise RuntimeError(f"WS handshake failed: {status_line}")
        self._buf = self._buf[header_end:]

    def _read_exact(self, n: int) -> bytes:
        while len(self._buf) < n:
            chunk = self.sock.recv(4096)
            if not chunk:
                raise RuntimeError("WS closed before frame")
            self._buf += chunk
        out, self._buf = self._buf[:n], self._buf[n:]
        return out

    def send_text(self, text: str) -> None:
        self.sock.sendall(encode_ws_frame(0x1, text.encode("utf-8")))

    def send_pong(self, payload: bytes = b"") -> None:
        self.sock.sendall(encode_ws_frame(0xA, payload))

    def recv_text(self, timeout: float = 5.0) -> str:
        deadline = time.time() + timeout
        self.sock.settimeout(timeout)
        while time.time() < deadline:
            opcode, payload = read_ws_raw_frame(self._read_exact)
            if opcode == 0x8:
                raise RuntimeError("WS connection closed by peer")
            if opcode == 0x9:
                self.send_pong(payload)
                continue
            if opcode == 0xA:
                continue
            if opcode == 0x1:
                return payload.decode("utf-8", errors="replace")
        raise TimeoutError("No WS text frame received")

    def close(self) -> None:
        try:
            self.sock.sendall(encode_ws_frame(0x8, b""))
        except Exception:
            pass
        try:
            self.sock.close()
        except Exception:
            pass

    def __enter__(self) -> "WsClient":
        return self

    def __exit__(self, *_args: object) -> None:
        self.close()


def ws_connect_and_recv(
    host: str,
    port: int,
    path: str,
    *,
    headers: Optional[dict[str, str]] = None,
    trigger_fn: Optional[Callable[[], None]] = None,
    timeout: float = 5.0,
) -> str:
    """Connect over WebSocket, optionally fire `trigger_fn`, and return first text frame."""
    with WsClient(host, port, path, headers=headers, timeout=timeout) as ws:
        if trigger_fn:
            trigger_fn()
        return ws.recv_text(timeout=timeout)
