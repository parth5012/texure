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


def try_pop_ws_frame(buf: bytearray) -> Optional[tuple[bool, int, bytes]]:
    """Inspect `buf` non-destructively; pop and return `(fin, opcode, payload)` only when complete."""
    if len(buf) < 2:
        return None
    b1, b2 = buf[0], buf[1]
    fin = (b1 & 0x80) != 0
    opcode = b1 & 0x0F
    masked = (b2 & 0x80) != 0
    length = b2 & 0x7F
    offset = 2
    if length == 126:
        if len(buf) < offset + 2:
            return None
        length = struct.unpack("!H", buf[offset : offset + 2])[0]
        offset += 2
    elif length == 127:
        if len(buf) < offset + 8:
            return None
        length = struct.unpack("!Q", buf[offset : offset + 8])[0]
        offset += 8
    mask_len = 4 if masked else 0
    total = offset + mask_len + length
    if len(buf) < total:
        return None
    mask = bytes(buf[offset : offset + 4]) if masked else b""
    offset += mask_len
    payload = bytearray(buf[offset : offset + length])
    if masked:
        for i in range(length):
            payload[i] ^= mask[i % 4]
    del buf[:total]
    return fin, opcode, bytes(payload)


def read_ws_frame(read_exact: Callable[[int], bytes]) -> Optional[str]:
    """Read one RFC 6455 frame; return UTF-8 text payload or None on control frame."""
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
    if opcode == 0x8:
        raise RuntimeError("WS connection closed by peer")
    if opcode in (0x9, 0xA):
        return None
    if opcode == 0x1:
        return payload.decode("utf-8", errors="replace")
    return None


class WsClient:
    """Bidirectional stdlib WebSocket client preserving incomplete frames and strict deadlines."""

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
        self._buf = bytearray()
        self._fragments = bytearray()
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

        deadline = time.monotonic() + timeout
        while b"\r\n\r\n" not in self._buf:
            self._recv_more(deadline)
        header_end = self._buf.index(b"\r\n\r\n") + 4
        status_line = bytes(self._buf[:header_end]).decode("utf-8", errors="replace").splitlines()[0]
        if "101" not in status_line:
            self.close()
            raise RuntimeError(f"WS handshake failed: {status_line}")
        del self._buf[:header_end]

    def _recv_more(self, deadline: float) -> None:
        remaining = deadline - time.monotonic()
        if remaining <= 0:
            raise TimeoutError("WS receive deadline exceeded")
        self.sock.settimeout(remaining)
        try:
            chunk = self.sock.recv(4096)
        except socket.timeout as exc:
            raise TimeoutError("WS socket receive timed out") from exc
        if not chunk:
            raise RuntimeError("WS connection closed before frame completed")
        self._buf.extend(chunk)

    def send_text(self, text: str) -> None:
        self.sock.sendall(encode_ws_frame(0x1, text.encode("utf-8")))

    def send_pong(self, payload: bytes = b"") -> None:
        self.sock.sendall(encode_ws_frame(0xA, payload))

    def recv_text(self, timeout: float = 5.0) -> str:
        deadline = time.monotonic() + timeout
        while True:
            frame = try_pop_ws_frame(self._buf)
            if frame is None:
                self._recv_more(deadline)
                continue
            fin, opcode, payload = frame
            if opcode == 0x8:
                raise RuntimeError("WS connection closed by peer")
            if opcode == 0x9:
                self.send_pong(payload)
                continue
            if opcode == 0xA:
                continue
            if opcode == 0x1:
                if fin and not self._fragments:
                    return payload.decode("utf-8", errors="replace")
                self._fragments.extend(payload)
                if fin:
                    out = bytes(self._fragments).decode("utf-8", errors="replace")
                    self._fragments.clear()
                    return out
            elif opcode == 0x0 and self._fragments:
                self._fragments.extend(payload)
                if fin:
                    out = bytes(self._fragments).decode("utf-8", errors="replace")
                    self._fragments.clear()
                    return out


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
