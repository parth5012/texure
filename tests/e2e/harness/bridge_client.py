"""HTTP client and tree lookup helpers for talking to Texure Bridge and inspector."""

from __future__ import annotations

import json
import urllib.error
import urllib.request
from typing import Any, Optional


def http_req(
    method: str,
    path: str,
    *,
    base_url: str,
    token: Optional[str] = None,
    body: Any = None,
    headers: Optional[dict[str, str]] = None,
    timeout: float = 15.0,
) -> tuple[int, dict[str, str], bytes]:
    """Perform an HTTP request and return (status, response_headers, raw_bytes)."""
    url = base_url.rstrip("/") + path
    hdrs = dict(headers or {})
    if token is not None:
        hdrs["Authorization"] = f"Bearer {token}"
    data: Optional[bytes] = None
    if body is not None:
        if isinstance(body, (dict, list)):
            data = json.dumps(body).encode("utf-8")
            hdrs.setdefault("Content-Type", "application/json")
        elif isinstance(body, str):
            data = body.encode("utf-8")
        else:
            data = body
    req = urllib.request.Request(url, data=data, headers=hdrs, method=method)
    try:
        with urllib.request.urlopen(req, timeout=timeout) as resp:
            return resp.status, dict(resp.headers), resp.read()
    except urllib.error.HTTPError as exc:
        return exc.code, dict(exc.headers), exc.read()


def http_json(
    method: str,
    path: str,
    *,
    base_url: str,
    token: Optional[str] = None,
    body: Any = None,
    headers: Optional[dict[str, str]] = None,
    timeout: float = 15.0,
) -> tuple[int, dict[str, str], Any]:
    """Perform an HTTP request and decode a JSON response body when present."""
    status, hdrs, raw = http_req(
        method,
        path,
        base_url=base_url,
        token=token,
        body=body,
        headers=headers,
        timeout=timeout,
    )
    if not raw:
        return status, hdrs, {}
    try:
        parsed = json.loads(raw.decode("utf-8"))
    except Exception:
        parsed = {"raw": raw.decode("utf-8", errors="replace")}
    return status, hdrs, parsed


def find_node(
    tree: dict[str, Any],
    *,
    node_id: Optional[str] = None,
    text: Optional[str] = None,
    cls: Optional[str] = None,
    editable: Optional[bool] = None,
) -> tuple[Optional[int], Optional[dict[str, Any]]]:
    """Return `(index, node_dict)` for the first node matching all supplied criteria."""
    for idx, node in enumerate(tree.get("nodes", [])):
        if node_id and node.get("id") != node_id:
            continue
        if text and (node.get("text") or "").find(text) < 0:
            continue
        if cls and node.get("cls") != cls:
            continue
        if editable is not None and node.get("editable") != editable:
            continue
        return idx, node
    return None, None
