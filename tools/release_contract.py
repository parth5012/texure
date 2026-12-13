#!/usr/bin/env python3
"""Release pipeline contract checker and stdlib-only YAML subset parser.

Validates `.github/workflows/ci.yml`, `crates/texure-server/Cargo.toml`,
`Cargo.toml`, `docs/release-runbook.md`, and `tools/fixtures/release_body_template.md`
against the release contract in `DECISIONS.md` (#164) and `docs/lld-ci.md`
without publishing or modifying repository files.
"""

from __future__ import annotations

import argparse
import json
import re
import sys

if sys.version_info < (3, 11):
    raise RuntimeError("tools/release_contract.py requires Python 3.11+ (stdlib tomllib)")

import tomllib
from dataclasses import dataclass
from pathlib import Path
from typing import Any

WRITE_FIRST: bool = False

TOOLS_DIR = Path(__file__).resolve().parent
DEFAULT_REPO_ROOT = TOOLS_DIR.parent
MANIFEST_PATH = TOOLS_DIR / "fixtures" / "release_contract_manifest.json"
DEFAULT_TEMPLATE_PATH = TOOLS_DIR / "fixtures" / "release_body_template.md"


class YamlParseError(ValueError):
    """Raised when input violates the supported YAML subset."""


def _strip_yaml_comment(line: str) -> str:
    """Strip an unquoted `# ...` YAML comment from a single line."""
    in_single = False
    in_double = False
    i = 0
    n = len(line)
    while i < n:
        ch = line[i]
        if in_single:
            if ch == "'":
                if i + 1 < n and line[i + 1] == "'":
                    i += 2
                    continue
                in_single = False
        elif in_double:
            if ch == "\\":
                i += 2
                continue
            if ch == '"':
                in_double = False
        else:
            if ch == "'":
                in_single = True
            elif ch == '"':
                in_double = True
            elif ch == "#" and (i == 0 or line[i - 1] in (" ", "\t")):
                return line[:i].rstrip()
        i += 1
    return line.rstrip()


def _line_indent(raw_line: str, lineno: int) -> int:
    """Return leading space count; reject tabs in indentation."""
    count = 0
    for ch in raw_line:
        if ch == " ":
            count += 1
        elif ch == "\t":
            raise YamlParseError(f"Line {lineno}: tabs are not supported for YAML indentation")
        else:
            break
    return count


def _unquote_double(raw: str, lineno: int) -> str:
    if len(raw) < 2 or not (raw.startswith('"') and raw.endswith('"')):
        raise YamlParseError(f"Line {lineno}: invalid double-quoted scalar {raw!r}")
    out: list[str] = []
    i = 1
    end = len(raw) - 1
    escapes = {
        "\\": "\\",
        '"': '"',
        "n": "\n",
        "t": "\t",
        "r": "\r",
        "0": "\0",
        "/": "/",
    }
    while i < end:
        ch = raw[i]
        if ch == "\\":
            if i + 1 >= end:
                raise YamlParseError(f"Line {lineno}: trailing escape in double-quoted string")
            nxt = raw[i + 1]
            out.append(escapes.get(nxt, nxt))
            i += 2
        else:
            out.append(ch)
            i += 1
    return "".join(out)


def _unquote_single(raw: str, lineno: int) -> str:
    if len(raw) < 2 or not (raw.startswith("'") and raw.endswith("'")):
        raise YamlParseError(f"Line {lineno}: invalid single-quoted scalar {raw!r}")
    return raw[1:-1].replace("''", "'")


def _split_flow_items(inner: str, lineno: int) -> list[str]:
    """Split comma-separated flow collection items respecting quotes and nesting."""
    items: list[str] = []
    buf: list[str] = []
    in_single = False
    in_double = False
    depth = 0
    i = 0
    n = len(inner)
    while i < n:
        ch = inner[i]
        if in_single:
            buf.append(ch)
            if ch == "'":
                if i + 1 < n and inner[i + 1] == "'":
                    buf.append(inner[i + 1])
                    i += 2
                    continue
                in_single = False
        elif in_double:
            buf.append(ch)
            if ch == "\\":
                if i + 1 < n:
                    buf.append(inner[i + 1])
                    i += 2
                    continue
            elif ch == '"':
                in_double = False
        else:
            if ch == "'":
                in_single = True
                buf.append(ch)
            elif ch == '"':
                in_double = True
                buf.append(ch)
            elif ch in ("[", "{"):
                depth += 1
                buf.append(ch)
            elif ch in ("]", "}"):
                depth -= 1
                if depth < 0:
                    raise YamlParseError(f"Line {lineno}: unbalanced closing {ch!r}")
                buf.append(ch)
            elif ch == "," and depth == 0:
                item = "".join(buf).strip()
                if item:
                    items.append(item)
                buf.clear()
            else:
                buf.append(ch)
        i += 1
    if in_single or in_double or depth != 0:
        raise YamlParseError(f"Line {lineno}: unterminated flow collection")
    tail = "".join(buf).strip()
    if tail:
        items.append(tail)
    return items


def _split_key_value(text: str, lineno: int) -> tuple[str, str] | None:
    """Split `key: value` outside quotes/flow brackets; return None if no mapping separator."""
    if not text:
        return None
    if text[0] in ("'", '"'):
        quote = text[0]
        i = 1
        n = len(text)
        while i < n:
            ch = text[i]
            if quote == "'" and ch == "'":
                if i + 1 < n and text[i + 1] == "'":
                    i += 2
                    continue
                break
            if quote == '"' and ch == "\\":
                i += 2
                continue
            if quote == '"' and ch == '"':
                break
            i += 1
        if i >= n:
            raise YamlParseError(f"Line {lineno}: unterminated quoted key in {text!r}")
        after = text[i + 1 :].lstrip(" ")
        if not after.startswith(":"):
            return None
        rest = after[1:]
        if rest and rest[0] not in (" ", "\t"):
            return None
        key = _unquote_single(text[: i + 1], lineno) if quote == "'" else _unquote_double(text[: i + 1], lineno)
        return key, rest.strip()

    depth = 0
    in_single = False
    in_double = False
    i = 0
    n = len(text)
    while i < n:
        ch = text[i]
        if in_single:
            if ch == "'":
                if i + 1 < n and text[i + 1] == "'":
                    i += 2
                    continue
                in_single = False
        elif in_double:
            if ch == "\\":
                i += 2
                continue
            if ch == '"':
                in_double = False
        else:
            if ch == "'":
                in_single = True
            elif ch == '"':
                in_double = True
            elif ch in ("[", "{"):
                depth += 1
            elif ch in ("]", "}"):
                depth = max(0, depth - 1)
            elif ch == ":" and depth == 0:
                if i + 1 == n or text[i + 1] in (" ", "\t"):
                    key = text[:i].strip()
                    val = text[i + 1 :].strip()
                    if not key:
                        raise YamlParseError(f"Line {lineno}: empty mapping key")
                    return key, val
        i += 1
    return None


def _parse_inline_value(raw: str, lineno: int) -> Any:
    """Parse a scalar or single-line flow collection."""
    s = raw.strip()
    if not s:
        return None
    if s.startswith('"') and s.endswith('"') and len(s) >= 2:
        return _unquote_double(s, lineno)
    if s.startswith("'") and s.endswith("'") and len(s) >= 2:
        return _unquote_single(s, lineno)
    if s.startswith("[") and s.endswith("]"):
        inner = s[1:-1].strip()
        if not inner:
            return []
        return [_parse_inline_value(part, lineno) for part in _split_flow_items(inner, lineno)]
    if s.startswith("{") and s.endswith("}") and not s.startswith("${{"):
        inner = s[1:-1].strip()
        if not inner:
            return {}
        out: dict[str, Any] = {}
        for part in _split_flow_items(inner, lineno):
            kv = _split_key_value(part, lineno)
            if kv is None:
                raise YamlParseError(f"Line {lineno}: expected key: value in flow mapping item {part!r}")
            key = kv[0]
            if key in out:
                raise YamlParseError(f"Line {lineno}: duplicate mapping key {key!r}")
            out[key] = _parse_inline_value(kv[1], lineno)
        return out
    if s in ("true", "True", "TRUE"):
        return True
    if s in ("false", "False", "FALSE"):
        return False
    if s in ("null", "Null", "NULL", "~"):
        return None
    if re.fullmatch(r"-?[0-9]+", s):
        return int(s)
    if re.fullmatch(r"-?[0-9]+\.[0-9]+", s):
        return float(s)
    return s


_BLOCK_SCALAR_RE = re.compile(r"^([|>])([+-]?[1-9]?|[1-9]?[+-]?)$")


class _YamlParser:
    def __init__(self, text: str) -> None:
        self.lines = text.replace("\r\n", "\n").replace("\r", "\n").split("\n")
        self.pos = 0

    def _next_meaningful(self, start: int | None = None) -> tuple[int, int, str] | None:
        idx = self.pos if start is None else start
        n = len(self.lines)
        while idx < n:
            raw = self.lines[idx]
            stripped_comment = _strip_yaml_comment(raw)
            content = stripped_comment.strip()
            if not content:
                idx += 1
                continue
            indent = _line_indent(raw, idx + 1)
            if indent == 0 and content in ("---", "..."):
                idx += 1
                continue
            return idx, indent, stripped_comment[indent:]
        return None

    def parse(self) -> Any:
        nxt = self._next_meaningful()
        if nxt is None:
            return None
        self.pos, indent, _ = nxt
        result = self._parse_block(indent)
        trailing = self._next_meaningful()
        if trailing is not None:
            raise YamlParseError(
                f"Line {trailing[0] + 1}: unexpected trailing YAML content at indent {trailing[1]}"
            )
        return result

    def _parse_block(self, min_indent: int) -> Any:
        nxt = self._next_meaningful()
        if nxt is None:
            return None
        idx, indent, content = nxt
        if indent < min_indent:
            return None
        self.pos = idx
        if content == "-" or content.startswith("- "):
            return self._parse_sequence(indent)
        if _split_key_value(content, idx + 1) is not None:
            return self._parse_mapping(indent)
        self.pos = idx + 1
        return _parse_inline_value(content, idx + 1)

    def _parse_sequence(self, seq_indent: int) -> list[Any]:
        items: list[Any] = []
        while True:
            nxt = self._next_meaningful()
            if nxt is None:
                break
            idx, indent, content = nxt
            if indent != seq_indent or not (content == "-" or content.startswith("- ")):
                break
            self.pos = idx + 1
            after_dash = content[1:]
            spaces = len(after_dash) - len(after_dash.lstrip(" "))
            rest = after_dash.lstrip(" ")
            if not rest:
                child = self._next_meaningful()
                if child is not None and child[1] > seq_indent:
                    items.append(self._parse_block(child[1]))
                else:
                    items.append(None)
                continue

            if rest == "-" or rest.startswith("- "):
                # Inline nested sequence, e.g. `- - item`
                sub_indent = seq_indent + 1 + spaces
                saved_line = self.lines[idx]
                self.lines[idx] = (" " * sub_indent) + rest
                self.pos = idx
                try:
                    items.append(self._parse_sequence(sub_indent))
                finally:
                    self.lines[idx] = saved_line
                continue

            kv = _split_key_value(rest, idx + 1)
            if kv is not None:
                map_indent = seq_indent + 1 + spaces
                item_map: dict[str, Any] = {
                    kv[0]: self._parse_mapping_value(kv[1], map_indent, idx + 1)
                }
                more = self._parse_mapping(map_indent)
                for mk, mv in more.items():
                    if mk in item_map:
                        raise YamlParseError(f"Line {idx + 1}: duplicate mapping key {mk!r}")
                    item_map[mk] = mv
                items.append(item_map)
                continue

            items.append(_parse_inline_value(rest, idx + 1))
        return items

    def _parse_mapping(self, map_indent: int) -> dict[str, Any]:
        mapping: dict[str, Any] = {}
        while True:
            nxt = self._next_meaningful()
            if nxt is None:
                break
            idx, indent, content = nxt
            if indent != map_indent:
                break
            if content == "-" or content.startswith("- "):
                break
            kv = _split_key_value(content, idx + 1)
            if kv is None:
                raise YamlParseError(f"Line {idx + 1}: expected mapping entry, got {content!r}")
            self.pos = idx + 1
            key, val_part = kv
            if key in mapping:
                raise YamlParseError(f"Line {idx + 1}: duplicate mapping key {key!r}")
            mapping[key] = self._parse_mapping_value(val_part, map_indent, idx + 1)
        return mapping

    def _parse_mapping_value(self, val_part: str, parent_indent: int, lineno: int) -> Any:
        m = _BLOCK_SCALAR_RE.match(val_part)
        if m:
            style, modifiers = m.groups()
            return self._parse_block_scalar(style, modifiers, parent_indent)

        if val_part == "":
            nxt = self._next_meaningful()
            if nxt is None:
                return None
            _, next_indent, next_content = nxt
            if next_indent == parent_indent and (
                next_content == "-" or next_content.startswith("- ")
            ):
                return self._parse_sequence(next_indent)
            if next_indent > parent_indent:
                return self._parse_block(next_indent)
            return None

        return _parse_inline_value(val_part, lineno)

    def _parse_block_scalar(self, style: str, modifiers: str, parent_indent: int) -> str:
        chomp = "clip"
        explicit_indent: int | None = None
        for ch in modifiers:
            if ch == "-":
                chomp = "strip"
            elif ch == "+":
                chomp = "keep"
            elif ch.isdigit():
                explicit_indent = int(ch)

        n = len(self.lines)
        block_indent: int | None = (
            parent_indent + explicit_indent if explicit_indent is not None else None
        )

        scan = self.pos
        if block_indent is None:
            while scan < n:
                raw = self.lines[scan]
                if raw.strip() == "":
                    scan += 1
                    continue
                ind = _line_indent(raw, scan + 1)
                if ind <= parent_indent:
                    return ""
                block_indent = ind
                break
            if block_indent is None:
                self.pos = n
                return ""

        collected: list[str] = []
        while self.pos < n:
            raw = self.lines[self.pos]
            if raw.strip() == "":
                # Only preserve blank lines that belong to the block (don't swallow trailing blanks past EOF)
                collected.append("")
                self.pos += 1
                continue
            ind = _line_indent(raw, self.pos + 1)
            if ind < block_indent:
                break
            collected.append(raw[block_indent:])
            self.pos += 1

        # Trim trailing empty lines for clip/strip; keep tracks them
        trailing_empties = 0
        while collected and collected[-1] == "":
            collected.pop()
            trailing_empties += 1

        if not collected:
            return "\n" * trailing_empties if chomp == "keep" else ""

        if style == "|":
            body = "\n".join(collected)
        else:
            body = _fold_block_lines(collected)

        if chomp == "strip":
            return body
        if chomp == "keep":
            return body + "\n" * (trailing_empties + 1)
        return body + "\n"


def _fold_block_lines(lines: list[str]) -> str:
    """Fold YAML `>` lines per YAML 1.2: single blank line between paragraphs = one `\\n`."""
    out: list[str] = []
    i = 0
    n = len(lines)
    prev_was_indented = False
    while i < n:
        line = lines[i]
        if line == "":
            blank_start = i
            while i < n and lines[i] == "":
                i += 1
            blank_count = i - blank_start
            next_is_indented = i < n and lines[i].startswith((" ", "\t"))
            if blank_start == 0 or i >= n or prev_was_indented or next_is_indented:
                out.extend([""] * blank_count)
            else:
                out.extend([""] * (blank_count - 1))
            continue
        if line.startswith((" ", "\t")):
            out.append(line)
            prev_was_indented = True
            i += 1
            continue
        # Plain paragraph lines fold with spaces until blank or indented line
        para = [line]
        while i + 1 < n and lines[i + 1] != "" and not lines[i + 1].startswith((" ", "\t")):
            i += 1
            para.append(lines[i])
        out.append(" ".join(para))
        prev_was_indented = False
        i += 1
    return "\n".join(out)


def parse_yaml_subset(text: str) -> Any:
    """Parse a YAML subset (mappings, sequences, flow lists/maps, scalars, `|`/`>`, comments)."""
    return _YamlParser(text).parse()


# ---------------------------------------------------------------------------
# Release body fixture rendering
# ---------------------------------------------------------------------------


_SEMVER_TAG_RE = re.compile(
    r"^v(?:0|[1-9][0-9]*)\.(?:0|[1-9][0-9]*)\.(?:0|[1-9][0-9]*)"
    r"(?:-(?:0|[1-9][0-9]*|[0-9]*[A-Za-z-][0-9A-Za-z-]*)(?:\.(?:0|[1-9][0-9]*|[0-9]*[A-Za-z-][0-9A-Za-z-]*))*)?$"
)
_SHA256_LINE_RE = re.compile(r"^[0-9a-fA-F]{64}  \S+$")
RELEASE_BODY_START = "<!-- texure-release-body:start -->"
RELEASE_BODY_END = "<!-- texure-release-body:end -->"


def merge_release_body(existing_body: str, managed_body: str) -> str:
    """Replace only the managed release-body section, keeping rollback notices and generated notes."""
    managed = managed_body.strip()
    existing = existing_body or ""
    if not existing.strip():
        return f"{managed}\n"

    s_idx = existing.find(RELEASE_BODY_START)
    e_idx = existing.find(RELEASE_BODY_END)
    if s_idx != -1 and e_idx != -1 and e_idx > s_idx:
        prefix = existing[:s_idx].rstrip()
        suffix = existing[e_idx + len(RELEASE_BODY_END) :].lstrip()
        parts = [p for p in (prefix, managed, suffix) if p]
        return "\n\n".join(parts) + "\n"

    heading_idx = existing.find("## texure-server ")
    notes_idx = existing.find("## What's Changed")
    if heading_idx != -1 and (notes_idx == -1 or heading_idx < notes_idx):
        prefix = existing[:heading_idx].rstrip()
        suffix = existing[notes_idx:].lstrip() if notes_idx != -1 else ""
        parts = [p for p in (prefix, managed, suffix) if p]
        return "\n\n".join(parts) + "\n"

    if notes_idx != -1:
        prefix = existing[:notes_idx].rstrip()
        suffix = existing[notes_idx:].lstrip()
        parts = [p for p in (prefix, managed, suffix) if p]
        return "\n\n".join(parts) + "\n"

    return f"{existing.rstrip()}\n\n{managed}\n"


def render_release_body(template_text: str, version: str, sha256sums: str) -> str:
    """Render release body template with version, crate version, and SHA256SUMS.txt."""
    ver = version.strip()
    sums = sha256sums.strip()
    if not _SEMVER_TAG_RE.fullmatch(ver):
        raise ValueError(f"version must match vX.Y.Z SemVer tag format, got {ver!r}")
    if not sums:
        raise ValueError("sha256sums must not be empty")
    for line in sums.splitlines():
        if not _SHA256_LINE_RE.fullmatch(line):
            raise ValueError(
                f"sha256sums line must match '<64-hex>  <filename>', got {line!r}"
            )
    for required in ("{{VERSION}}", "{{CRATE_VERSION}}", "{{SHA256SUMS}}"):
        if required not in template_text:
            raise ValueError(f"Release body template missing required placeholder: {required}")
    crate_ver = ver[1:]
    rendered = (
        template_text.replace("{{VERSION}}", ver)
        .replace("{{CRATE_VERSION}}", crate_ver)
        .replace("{{SHA256SUMS}}", sums)
    )
    leftover = re.findall(r"\{\{.*?\}\}", rendered)
    if leftover:
        raise ValueError(f"Unrendered template placeholders remain: {leftover}")
    return rendered


def verify_release_tag(
    tag: str, repo_root: Path = DEFAULT_REPO_ROOT, manifest: dict[str, Any] | None = None
) -> list[str]:
    """Verify `tag` (`vX.Y.Z`) matches workspace and texure-contract dependency versions."""
    cfg = manifest if manifest is not None else load_manifest()
    errors: list[str] = []
    clean_tag = tag.strip()
    if not _SEMVER_TAG_RE.fullmatch(clean_tag):
        return [f"release tag must match vX.Y.Z SemVer format, got {clean_tag!r}"]
    expected_ver = clean_tag[1:]

    ws_cargo = tomllib.loads((repo_root / cfg["workspace_cargo_toml"]).read_text(encoding="utf-8"))
    ws_version = ws_cargo.get("workspace", {}).get("package", {}).get("version")
    if str(ws_version) != expected_ver:
        errors.append(
            f"tag {clean_tag} ({expected_ver}) does not match {cfg['workspace_cargo_toml']} "
            f"[workspace.package].version={ws_version!r}"
        )

    srv_cargo = tomllib.loads((repo_root / cfg["server_cargo_toml"]).read_text(encoding="utf-8"))
    deps = srv_cargo.get("dependencies")
    contract_dep = deps.get("texure-contract") if isinstance(deps, dict) else None
    pin_ver = (
        str(contract_dep.get("version", "")).lstrip("=^~")
        if isinstance(contract_dep, dict)
        else ""
    )
    if pin_ver != expected_ver:
        errors.append(
            f"tag {clean_tag} ({expected_ver}) does not match {cfg['server_cargo_toml']} "
            f"texure-contract version={pin_ver!r}"
        )
    return errors


# ---------------------------------------------------------------------------
# Release contract checks
# ---------------------------------------------------------------------------


@dataclass(frozen=True)
class ContractReport:
    write_first: bool
    checks: dict[str, list[str]]

    @property
    def passed(self) -> bool:
        return all(not errs for errs in self.checks.values())


def load_manifest(manifest_path: Path = MANIFEST_PATH) -> dict[str, Any]:
    return json.loads(manifest_path.read_text(encoding="utf-8"))


def _as_list(value: Any) -> list[str]:
    if value is None:
        return []
    if isinstance(value, str):
        return [value]
    if isinstance(value, list):
        return [str(v) for v in value]
    return [str(value)]


def collect_release_jobs(workflow: dict[str, Any]) -> list[tuple[str, dict[str, Any]]]:
    """Return `(job_id, job_dict)` for `release` and jobs transitively depending on it."""
    jobs = workflow.get("jobs")
    if not isinstance(jobs, dict) or "release" not in jobs:
        return []

    selected: set[str] = {"release"}
    changed = True
    while changed:
        changed = False
        for job_id, job_cfg in jobs.items():
            if job_id in selected or not isinstance(job_cfg, dict):
                continue
            needs = set(_as_list(job_cfg.get("needs")))
            if needs & selected:
                selected.add(job_id)
                changed = True

    # Order with `release` first, then topological order over `needs`
    ordered: list[tuple[str, dict[str, Any]]] = []
    remaining = set(selected)
    while remaining:
        progressed = False
        for job_id in list(jobs.keys()):
            if job_id not in remaining:
                continue
            job_cfg = jobs[job_id]
            needs = set(_as_list(job_cfg.get("needs"))) if isinstance(job_cfg, dict) else set()
            if not (needs & remaining):
                if isinstance(job_cfg, dict):
                    ordered.append((job_id, job_cfg))
                remaining.remove(job_id)
                progressed = True
        if not progressed:
            for job_id in sorted(remaining):
                job_cfg = jobs[job_id]
                if isinstance(job_cfg, dict):
                    ordered.append((job_id, job_cfg))
            break
    return ordered


def _iter_job_steps(release_jobs: list[tuple[str, dict[str, Any]]]) -> list[tuple[str, dict[str, Any]]]:
    out: list[tuple[str, dict[str, Any]]] = []
    for job_id, job_cfg in release_jobs:
        steps = job_cfg.get("steps")
        if isinstance(steps, list):
            for step in steps:
                if isinstance(step, dict):
                    out.append((job_id, step))
    return out


def _job_run_scripts(release_jobs: list[tuple[str, dict[str, Any]]]) -> list[tuple[str, str]]:
    scripts: list[tuple[str, str]] = []
    for job_id, step in _iter_job_steps(release_jobs):
        run = step.get("run")
        if isinstance(run, str) and run.strip():
            scripts.append((job_id, run))
    return scripts


def _extract_matrix_entries(release_job: dict[str, Any]) -> list[dict[str, Any]]:
    strategy = release_job.get("strategy")
    if not isinstance(strategy, dict):
        return []
    matrix = strategy.get("matrix")
    if not isinstance(matrix, dict):
        return []
    include = matrix.get("include")
    if isinstance(include, list):
        return [entry for entry in include if isinstance(entry, dict)]
    targets = matrix.get("target")
    if isinstance(targets, list):
        return [{"target": t} for t in targets]
    return []


_POSITIVE_TAG_IF_RE = re.compile(
    r"^(?:\$\{\{\s*)?startsWith\(\s*github\.ref\s*,\s*['\"]refs/tags/v['\"]\s*\)(?:\s*\}\})?$"
)


def _strip_shell_comments(script: str) -> list[str]:
    """Return non-empty, non-comment logical shell lines with `\\` continuations joined."""
    joined = re.sub(r"\\\r?\n", " ", script)
    lines: list[str] = []
    for raw in joined.splitlines():
        s = raw.strip()
        if not s or s.startswith("#"):
            continue
        lines.append(s)
    return lines


def _extract_gh_release_cmds(script: str) -> list[str]:
    """Extract `gh release (create|upload|edit) ...` invocations from a shell script."""
    cmds: list[str] = []
    for line in _strip_shell_comments(script):
        if re.match(r"^(?:echo|printf)\b", line):
            continue
        for m in re.finditer(r"\bgh\s+release\s+(?:create|upload)\b[^;&|\n]*", line):
            cmds.append(m.group(0))
    return cmds


def _effective_env_has(
    workflow: dict[str, Any], job_cfg: dict[str, Any], step: dict[str, Any], var_name: str
) -> bool:
    """Resolve effective env with step > job > workflow precedence (empty inner overrides)."""
    effective: str | None = None
    for container in (workflow, job_cfg, step):
        env_map = container.get("env")
        if isinstance(env_map, dict) and var_name in env_map:
            val = env_map[var_name]
            effective = "" if val is None else str(val).strip()
    return bool(effective)


def _job_ancestors(jobs: dict[str, Any]) -> dict[str, set[str]]:
    """Compute transitive `needs` ancestors for every job in `jobs`."""
    direct: dict[str, set[str]] = {}
    for jid, jcfg in jobs.items():
        if isinstance(jcfg, dict):
            direct[jid] = set(_as_list(jcfg.get("needs")))
        else:
            direct[jid] = set()

    ancestors: dict[str, set[str]] = {}
    for jid in direct:
        seen: set[str] = set()
        stack = list(direct[jid])
        while stack:
            dep = stack.pop()
            if dep in seen:
                continue
            seen.add(dep)
            stack.extend(direct.get(dep, ()))
        ancestors[jid] = seen
    return ancestors


def check_release_targets(workflow: dict[str, Any], manifest: dict[str, Any]) -> list[str]:
    errors: list[str] = []
    on_cfg = workflow.get("on")
    if not isinstance(on_cfg, dict):
        errors.append("workflow missing `on` trigger mapping")
    else:
        push_cfg = on_cfg.get("push")
        tags = _as_list(push_cfg.get("tags")) if isinstance(push_cfg, dict) else []
        has_v_glob = any(t in ("v*", "refs/tags/v*") for t in tags)
        has_negation = any(t.startswith("!v") or t.startswith("!refs/tags/v") for t in tags)
        if not has_v_glob or has_negation:
            errors.append(
                f"workflow `on.push.tags` must include `v*` without `v*` exclusions (found {tags!r})"
            )

    concurrency = workflow.get("concurrency")
    if not isinstance(concurrency, dict):
        errors.append(
            "workflow missing `concurrency` mapping with tag-protected `cancel-in-progress`"
        )
    else:
        cancel_expr = concurrency.get("cancel-in-progress")
        cancel_ok = cancel_expr is False or (
            isinstance(cancel_expr, str)
            and bool(
                re.fullmatch(
                    r"(?:\$\{\{\s*)?!\s*startsWith\(\s*github\.ref\s*,\s*['\"]refs/tags/v['\"]\s*\)(?:\s*\}\})?",
                    cancel_expr.strip(),
                )
            )
        )
        if cancel_expr is True or not cancel_ok:
            errors.append(
                "`concurrency.cancel-in-progress` must be `!startsWith(github.ref, 'refs/tags/v')` (or false) so tag releases are never aborted mid-publish"
            )

    jobs = workflow.get("jobs")
    if not isinstance(jobs, dict) or not isinstance(jobs.get("release"), dict):
        errors.append("workflow missing `jobs.release` mapping")
        return errors

    release_jobs = collect_release_jobs(workflow)
    for jid, jcfg in release_jobs:
        if_expr = str(jcfg.get("if") or "").strip()
        if not _POSITIVE_TAG_IF_RE.fullmatch(if_expr):
            errors.append(
                f"`jobs.{jid}.if` must positively guard on `startsWith(github.ref, 'refs/tags/v')` (found {if_expr!r})"
            )

    release_job = jobs["release"]
    entries = _extract_matrix_entries(release_job)
    observed_targets = [str(e.get("target", "")) for e in entries if e.get("target")]
    expected_targets = set(manifest["required_targets"])
    forbidden_targets = set(manifest["forbidden_targets"])
    expected_runners: dict[str, str] = manifest.get("runners") or {}

    if set(observed_targets) != expected_targets:
        errors.append(
            "release matrix targets mismatch: "
            f"expected {sorted(expected_targets)}, found {observed_targets}"
        )

    for entry in entries:
        tgt = str(entry.get("target") or "")
        if tgt in expected_runners and str(entry.get("os") or "") != expected_runners[tgt]:
            errors.append(
                f"target {tgt}: expected runner {expected_runners[tgt]!r}, found {entry.get('os')!r}"
            )

    for bad in forbidden_targets:
        if bad in observed_targets:
            errors.append(f"forbidden target {bad!r} present in release matrix")

    serialized = json.dumps(release_jobs)
    for bad in forbidden_targets:
        if bad in serialized:
            errors.append(f"forbidden target {bad!r} referenced in release jobs")

    return errors


def check_build_and_archives(workflow: dict[str, Any], manifest: dict[str, Any]) -> list[str]:
    errors: list[str] = []
    release_jobs = collect_release_jobs(workflow)
    if not release_jobs:
        return ["workflow missing `jobs.release`"]

    pkg_name = str(manifest.get("package") or "texure-server")
    release_job = release_jobs[0][1]
    entries = _extract_matrix_entries(release_job)
    by_target = {str(e.get("target")): e for e in entries if e.get("target")}

    # Verify cargo build -p <package> uses --release and --target ${{ matrix.target }} (no placeholder -p texure)
    release_scripts = [run for jid, run in _job_run_scripts(release_jobs) if jid == "release"]
    joined_release_runs = "\n".join(release_scripts)

    build_cmds = [
        line
        for script in release_scripts
        for line in _strip_shell_comments(script)
        if re.search(r"\bcargo\s+build\b", line)
    ]
    has_valid_build = any(
        "--release" in cmd
        and re.search(rf"(?:-p|--package)\s+{re.escape(pkg_name)}\b", cmd)
        and re.search(r"--target\s+\$\{\{\s*matrix\.target\s*\}\}", cmd)
        for cmd in build_cmds
    )
    if not has_valid_build:
        errors.append(
            f"release build step must invoke `cargo build --release --target ${{{{ matrix.target }}}} -p {pkg_name}`"
        )

    if re.search(r"-p\s+texure(?:\s|$)", joined_release_runs):
        errors.append(
            f"release build step still references placeholder `-p texure` instead of `-p {pkg_name}`"
        )

    # Verify packaging steps (.tar.gz and .zip) and artifact transfer steps
    if not re.search(r"\btar\b[^\n]*-c[^\n]*z[^\n]*f\b[^\n]*matrix\.asset_name", joined_release_runs):
        errors.append("release job missing Linux `.tar.gz` packaging step (`tar ... -czf ... matrix.asset_name`)")
    if not re.search(r"\bCompress-Archive\b[^\n]*matrix\.asset_name", joined_release_runs):
        errors.append("release job missing Windows `.zip` packaging step (`Compress-Archive ... matrix.asset_name`)")

    release_steps = [step for jid, step in _iter_job_steps(release_jobs) if jid == "release"]
    has_upload_artifact = any(
        str(step.get("uses") or "").startswith("actions/upload-artifact@")
        and isinstance(step.get("with"), dict)
        and "release-${{ matrix.target }}" in str(step["with"].get("name") or "")
        and step["with"].get("overwrite") is True
        for step in release_steps
    )
    if not has_upload_artifact:
        errors.append(
            "release job missing `actions/upload-artifact@v4` step with `name: release-${{ matrix.target }}` and `overwrite: true`"
        )

    if len(release_jobs) > 1:
        publish_steps = [step for jid, step in _iter_job_steps(release_jobs) if jid != "release"]
        has_download_artifact = any(
            str(step.get("uses") or "").startswith("actions/download-artifact@")
            and isinstance(step.get("with"), dict)
            and str(step["with"].get("pattern") or "").startswith("release-")
            for step in publish_steps
        )
        if not has_download_artifact:
            errors.append(
                "downstream release publish job missing `actions/download-artifact@v4` step with `pattern: release-*`"
            )

    jobs = workflow.get("jobs")
    lint_job = jobs.get("lint") if isinstance(jobs, dict) else None
    if not isinstance(lint_job, dict):
        errors.append("workflow missing `jobs.lint`")
    else:
        lint_runs = "\n".join(
            str(s.get("run") or "") for s in (lint_job.get("steps") or []) if isinstance(s, dict)
        )
        if "tools/release_contract.py" not in lint_runs or "unittest discover -s tools" not in lint_runs:
            errors.append(
                "`jobs.lint` must execute `tools/release_contract.py` and `unittest discover -s tools`"
            )

    all_release_json = json.dumps(release_jobs)
    expected_binaries: dict[str, str] = manifest["binaries"]
    expected_exts: dict[str, str] = manifest["archive_extensions"]

    for target, expected_bin in expected_binaries.items():
        entry = by_target.get(target)
        if entry is None:
            errors.append(f"missing release matrix entry for target {target!r}")
            continue

        # Binary name check (matrix `binary_name` or `binary` or script reference)
        bin_val = entry.get("binary_name") or entry.get("binary")
        if bin_val is not None:
            if str(bin_val) != expected_bin:
                errors.append(
                    f"target {target}: expected binary_name {expected_bin!r}, found {bin_val!r}"
                )
        elif expected_bin not in joined_release_runs:
            errors.append(
                f"target {target}: expected binary {expected_bin!r} in matrix or release steps"
            )

        # Archive extension + versioned naming (`texure-server-<tag>-<target>.<ext>`)
        ext = expected_exts[target]
        asset_val = entry.get("asset_name") or entry.get("archive_name") or entry.get("asset")
        if asset_val is not None:
            asset_str = str(asset_val)
            has_prefix = f"{pkg_name}-" in asset_str
            has_tag_expr = any(
                tok in asset_str
                for tok in ("github.ref_name", "GITHUB_REF_NAME")
            )
            has_target = (target in asset_str) or ("matrix.target" in asset_str)
            has_ext = asset_str.endswith(ext)
            if not (has_prefix and has_tag_expr and has_target and has_ext):
                errors.append(
                    f"target {target}: archive name {asset_str!r} must match "
                    f"`{pkg_name}-${{{{ github.ref_name }}}}-<target>{ext}`"
                )
        else:
            # Allow dynamic construction in packaging step if not in matrix field
            has_pattern = (
                f"{pkg_name}-" in all_release_json
                and ext in all_release_json
                and any(tok in all_release_json for tok in ("GITHUB_REF_NAME", "github.ref_name"))
            )
            if not has_pattern:
                errors.append(
                    f"target {target}: missing versioned archive pattern `{pkg_name}-<tag>-<target>{ext}`"
                )

    return errors


def check_checksum_step(workflow: dict[str, Any], manifest: dict[str, Any]) -> list[str]:
    errors: list[str] = []
    release_jobs = collect_release_jobs(workflow)
    if not release_jobs:
        return ["workflow missing `jobs.release`"]

    checksum_file = manifest["checksum_file"]
    esc_file = re.escape(checksum_file)
    checksum_write_re = re.compile(
        rf"(?:sha256sum|shasum\s+-a\s+256)\b[^>]*>\s*['\"]?{esc_file}['\"]?(?:\s|$)"
        rf"|Get-FileHash\b[^|\n]*\|[^\n]*(?:Out-File|Set-Content)\b[^\n]*\b{esc_file}\b"
    )

    found = False
    for _, run in _job_run_scripts(release_jobs):
        lines = _strip_shell_comments(run)
        for idx_line, line in enumerate(lines):
            if re.match(r"^(?:echo|printf)\b", line):
                continue
            m = checksum_write_re.search(line)
            if not m:
                continue
            cmd_text = m.group(0)
            if ".tar.gz" in cmd_text and ".zip" in cmd_text:
                found = True
                break
            # If checksum uses a shell array variable (e.g. "${archives[@]}"), verify the latest write reaches sha256sum
            var_match = re.search(r"\$\{?([A-Za-z_][A-Za-z0-9_]*)\[@\]\}?", cmd_text)
            if var_match:
                var_name = var_match.group(1)
                esc_var = re.escape(var_name)
                assign_re = re.compile(
                    rf"\b(?:mapfile|readarray)\b[^\n]*\b{esc_var}\b"
                    rf"|\b{esc_var}\s*="
                )
                mutate_re = re.compile(
                    rf"\b(?:mapfile|readarray)\b[^\n]*\b{esc_var}\b"
                    rf"|\b{esc_var}(?:\[[^\]]*\])?\+?="
                    rf"|\bunset\b[^\n]*\b{esc_var}\b"
                )
                for prev in reversed(lines[:idx_line]):
                    if mutate_re.search(prev):
                        if assign_re.search(prev) and ".tar.gz" in prev and ".zip" in prev:
                            found = True
                        break
                if found:
                    break
        if found:
            break

    if not found:
        errors.append(
            f"release pipeline missing checksum step writing `{checksum_file}` over both `.tar.gz` and `.zip` archives"
        )
    return errors


def check_upload_step(workflow: dict[str, Any], manifest: dict[str, Any]) -> list[str]:
    errors: list[str] = []
    release_jobs = collect_release_jobs(workflow)
    if not release_jobs:
        return ["workflow missing `jobs.release`"]

    checksum_file = manifest["checksum_file"]
    gh_cmds: list[str] = []
    for _, step in _iter_job_steps(release_jobs):
        run = step.get("run")
        if isinstance(run, str):
            gh_cmds.extend(_extract_gh_release_cmds(run))

    if not gh_cmds:
        errors.append("release pipeline missing `gh release` create/upload step")
        return errors

    create_cmds = [c for c in gh_cmds if re.search(r"\bgh\s+release\s+create\b", c)]
    upload_cmds = [c for c in gh_cmds if re.search(r"\bgh\s+release\s+upload\b", c)]
    if not create_cmds:
        errors.append("upload step must create GitHub release with `gh release create`")
    else:
        combined_create = "\n".join(create_cmds)
        if "--generate-notes" not in combined_create:
            errors.append("upload step must pass `--generate-notes` to `gh release create`")
        if "--notes-file" not in combined_create and "--notes " not in combined_create:
            errors.append("upload step must pass rendered release body (`--notes-file` or `--notes`)")

    for label, path_cmds in (("gh release create", create_cmds), ("gh release upload", upload_cmds)):
        for cmd in path_cmds:
            if checksum_file not in cmd:
                errors.append(f"`{label}` must upload `{checksum_file}` as a release asset")
            if ".tar.gz" not in cmd or ".zip" not in cmd:
                errors.append(f"`{label}` must upload both `.tar.gz` and `.zip` release archives")
            if "texure-server-" not in cmd:
                errors.append(f"`{label}` must reference `texure-server-` release archives")

    return errors


def _step_always_runs_in_job(step: dict[str, Any]) -> bool:
    """Return True only when step `if` cannot skip execution during a normal job run."""
    if "if" not in step or step["if"] is None:
        return True
    cond = step["if"]
    if cond is True:
        return True
    if not isinstance(cond, str):
        return False
    stripped = cond.strip()
    return stripped in ("true", "success()", "${{ true }}", "${{ success() }}") or bool(
        _POSITIVE_TAG_IF_RE.fullmatch(stripped)
    )


def check_cargo_publish_and_pin(
    workflow: dict[str, Any],
    server_cargo_toml: dict[str, Any],
    workspace_cargo_toml: dict[str, Any],
    manifest: dict[str, Any],
    repo_root: Path | None = None,
    server_cargo_rel: str | None = None,
) -> list[str]:
    errors: list[str] = []
    release_jobs = collect_release_jobs(workflow)
    if not release_jobs:
        errors.append("workflow missing `jobs.release`")
    else:
        token_env = manifest["publish_token_env"]
        publish_order: list[str] = list(manifest["publish_order"])
        jobs = workflow.get("jobs") if isinstance(workflow.get("jobs"), dict) else {}
        ancestors = _job_ancestors(jobs)

        # Tuple: (job_id, step_idx, char_offset)
        publish_events: list[tuple[tuple[str, int, int], str]] = []
        upload_events: list[tuple[str, int, int]] = []
        verify_tag_events: list[tuple[str, int, int]] = []
        steps_missing_token: list[str] = []
        upload_jobs_missing_perms: list[str] = []

        wf_perms = workflow.get("permissions")
        wf_contents_write = wf_perms == "write-all" or (
            isinstance(wf_perms, dict) and wf_perms.get("contents") == "write"
        )

        for job_id, job_cfg in release_jobs:
            job_perms = job_cfg.get("permissions")
            # GitHub job-level `permissions` overrides workflow-level `permissions` when defined.
            if isinstance(job_perms, dict):
                effective_contents_write = job_perms.get("contents") == "write"
            elif job_perms == "write-all":
                effective_contents_write = True
            elif job_perms is not None:
                effective_contents_write = False
            else:
                effective_contents_write = wf_contents_write
            job_has_gh_release = False
            for step_idx, step in enumerate(job_cfg.get("steps") or []):
                if not isinstance(step, dict):
                    continue
                run = step.get("run")
                if not isinstance(run, str):
                    continue
                stripped_run = "\n".join(_strip_shell_comments(run))
                if re.search(r"--verify-tag\b", stripped_run):
                    if _step_always_runs_in_job(step):
                        for m in re.finditer(r"--verify-tag\b", stripped_run):
                            verify_tag_events.append((job_id, step_idx, m.start()))
                    else:
                        errors.append(
                            f"`--verify-tag` guard step `{job_id}#step[{step_idx}]` must not be conditional (`if: {step.get('if')!r}`)"
                        )
                for m in re.finditer(r"\bgh\s+release\s+create\b", stripped_run):
                    upload_events.append((job_id, step_idx, m.start()))
                    job_has_gh_release = True
                if "cargo publish" in stripped_run:
                    step_has_publish = False
                    for m in re.finditer(r"cargo\s+publish\b([^\n]*)", stripped_run):
                        cmd = m.group(1)
                        for crate in publish_order:
                            if re.search(rf"(?:-p|--package)\s+{re.escape(crate)}\b", cmd):
                                publish_events.append(((job_id, step_idx, m.start()), crate))
                                step_has_publish = True
                    if step_has_publish and not _effective_env_has(workflow, job_cfg, step, token_env):
                        steps_missing_token.append(f"{job_id}#step[{step_idx}]")
            if job_has_gh_release and not effective_contents_write:
                upload_jobs_missing_perms.append(job_id)

        if upload_jobs_missing_perms:
            errors.append(
                f"job(s) creating GitHub Releases must set `permissions: contents: write`: {', '.join(upload_jobs_missing_perms)}"
            )

        if steps_missing_token:
            errors.append(
                f"cargo publish step(s) missing effective `{token_env}` env: {', '.join(steps_missing_token)}"
            )

        seen_crates = [crate for _, crate in publish_events]
        for crate in publish_order:
            if crate not in seen_crates:
                errors.append(f"release pipeline missing `cargo publish -p {crate}` step")

        def _precedes(a: tuple[str, int, int], b: tuple[str, int, int]) -> bool:
            if a[0] == b[0]:
                return (a[1], a[2]) < (b[1], b[2])
            return a[0] in ancestors.get(b[0], set())

        if not verify_tag_events:
            errors.append(
                "release pipeline missing `--verify-tag` guard asserting tag matches Cargo.toml versions"
            )
        else:
            if upload_events and not any(
                _precedes(v_pos, u_pos) for v_pos in verify_tag_events for u_pos in upload_events
            ):
                errors.append("`--verify-tag` guard must run before `gh release create`")
            if publish_events and not all(
                any(_precedes(v_pos, p_pos) for v_pos in verify_tag_events)
                for p_pos, _ in publish_events
            ):
                errors.append("`--verify-tag` guard must run before `cargo publish`")

        if all(c in seen_crates for c in publish_order):
            first_pos = {c: next(pos for pos, name in publish_events if name == c) for c in publish_order}
            if not _precedes(first_pos[publish_order[0]], first_pos[publish_order[1]]):
                errors.append(
                    f"`cargo publish` order invalid: expected {publish_order[0]} before {publish_order[1]}"
                )

        if upload_events and publish_events:
            for pub_pos, crate in publish_events:
                if not any(_precedes(up_pos, pub_pos) for up_pos in upload_events):
                    errors.append(
                        f"`cargo publish` ({crate}) must run after `gh release create` succeeds"
                    )
                    break

    # Check crates/texure-server/Cargo.toml pins texure-contract path AND version
    deps = server_cargo_toml.get("dependencies")
    contract_dep = deps.get("texure-contract") if isinstance(deps, dict) else None
    ws_version = (
        workspace_cargo_toml.get("workspace", {}).get("package", {}).get("version")
        if isinstance(workspace_cargo_toml, dict)
        else None
    )

    if (
        not isinstance(contract_dep, dict)
        or "version" not in contract_dep
        or "path" not in contract_dep
    ):
        errors.append(
            "crates/texure-server/Cargo.toml `[dependencies].texure-contract` must pin `version` alongside `path`"
        )
    else:
        if ws_version and str(contract_dep["version"]).lstrip("=^~") != str(ws_version):
            errors.append(
                f"crates/texure-server/Cargo.toml pins texure-contract={contract_dep['version']!r}, "
                f"expected workspace version {ws_version!r}"
            )
        if repo_root is not None:
            cargo_rel = server_cargo_rel or "crates/texure-server/Cargo.toml"
            resolved_dep = ((repo_root / cargo_rel).parent / str(contract_dep["path"])).resolve()
            expected_dep = (repo_root / "crates" / "texure-contract").resolve()
            if resolved_dep != expected_dep:
                errors.append(
                    f"crates/texure-server/Cargo.toml `texure-contract` path {contract_dep['path']!r} "
                    f"must resolve to {expected_dep}"
                )

    return errors


def _normalize_heading(text: str) -> str:
    cleaned = text.strip().lstrip("#").strip()
    cleaned = re.sub(r"^[0-9]+[.)]\s*", "", cleaned)
    cleaned = cleaned.replace("`", "")
    cleaned = re.sub(r"[^a-z0-9]+", " ", cleaned.lower()).strip()
    return cleaned


def check_runbook_and_reference(
    repo_root: Path, ci_text: str, manifest: dict[str, Any]
) -> list[str]:
    errors: list[str] = []
    if manifest.get("schema_version") != 1:
        errors.append(f"manifest `schema_version` must be 1 (got {manifest.get('schema_version')!r})")

    template_rel = str(manifest.get("release_body_template") or "")
    template_path = repo_root / template_rel if template_rel else None
    if template_rel and (template_path is None or not template_path.is_file()):
        errors.append(f"release body template missing: `{template_rel}`")

    runbook_rel = manifest["runbook_path"]
    runbook_path = repo_root / runbook_rel
    if not runbook_path.is_file():
        errors.append(f"required release runbook missing: `{runbook_rel}`")
    else:
        runbook_text = runbook_path.read_text(encoding="utf-8")
        headings = [
            _normalize_heading(line)
            for line in runbook_text.splitlines()
            if line.lstrip().startswith("#")
        ]
        for expected_section in manifest["required_runbook_sections"]:
            norm_expected = _normalize_heading(expected_section)
            if not any(norm_expected in h for h in headings):
                errors.append(
                    f"`{runbook_rel}` missing required section heading: {expected_section!r}"
                )

    repo_map_path = repo_root / "docs" / "repo-map.md"
    if not repo_map_path.is_file() or "release-runbook.md" not in repo_map_path.read_text(
        encoding="utf-8"
    ):
        errors.append("`docs/repo-map.md` must register `release-runbook.md`")

    # Also verify ci.yml or README.md references the runbook
    ref_candidates = [ci_text]
    readme_path = repo_root / "README.md"
    if readme_path.is_file():
        ref_candidates.append(readme_path.read_text(encoding="utf-8"))

    if not any("release-runbook.md" in txt for txt in ref_candidates):
        errors.append(
            "missing runbook link/reference to `docs/release-runbook.md` in `.github/workflows/ci.yml` or `README.md`"
        )
    return errors


def evaluate_release_contract(
    repo_root: Path = DEFAULT_REPO_ROOT, manifest: dict[str, Any] | None = None
) -> ContractReport:
    """Evaluate all release contract assertions against `repo_root`."""
    cfg = manifest if manifest is not None else load_manifest()
    ci_path = repo_root / cfg["ci_workflow"]
    ci_text = ci_path.read_text(encoding="utf-8")
    workflow = parse_yaml_subset(ci_text)
    if not isinstance(workflow, dict):
        raise ValueError(f"{ci_path} did not parse to a YAML mapping")

    server_cargo_rel = cfg["server_cargo_toml"]
    server_cargo = tomllib.loads((repo_root / server_cargo_rel).read_text(encoding="utf-8"))
    workspace_cargo = tomllib.loads(
        (repo_root / cfg["workspace_cargo_toml"]).read_text(encoding="utf-8")
    )

    checks = {
        "targets": check_release_targets(workflow, cfg),
        "build_and_archives": check_build_and_archives(workflow, cfg),
        "checksum_step": check_checksum_step(workflow, cfg),
        "upload_step": check_upload_step(workflow, cfg),
        "cargo_publish_and_pin": check_cargo_publish_and_pin(
            workflow,
            server_cargo,
            workspace_cargo,
            cfg,
            repo_root=repo_root,
            server_cargo_rel=server_cargo_rel,
        ),
        "runbook_and_reference": check_runbook_and_reference(repo_root, ci_text, cfg),
    }
    return ContractReport(write_first=bool(cfg.get("write_first", WRITE_FIRST)), checks=checks)


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(
        description="Validate texure release pipeline contract or render release body."
    )
    parser.add_argument("--repo-root", type=Path, default=DEFAULT_REPO_ROOT)
    parser.add_argument("--manifest", type=Path, default=MANIFEST_PATH)
    parser.add_argument("--json", action="store_true", help="Emit JSON summary.")
    parser.add_argument(
        "--verify-tag",
        help="Verify release tag (vX.Y.Z) matches workspace and texure-contract versions.",
    )
    parser.add_argument(
        "--render-body",
        action="store_true",
        help="Render release body markdown from template and SHA256SUMS.txt.",
    )
    parser.add_argument(
        "--version",
        help="Release tag/version for --render-body (e.g. v0.1.0).",
    )
    parser.add_argument(
        "--checksums-file",
        type=Path,
        help="Path to SHA256SUMS.txt for --render-body.",
    )
    parser.add_argument(
        "--template",
        type=Path,
        default=DEFAULT_TEMPLATE_PATH,
        help="Template markdown path for --render-body.",
    )
    parser.add_argument(
        "--existing-body",
        type=Path,
        help="Optional existing release body markdown to merge managed sections into during --render-body.",
    )
    parser.add_argument(
        "--output",
        type=Path,
        help="Output markdown path for --render-body (defaults to stdout).",
    )
    args = parser.parse_args(argv)

    manifest = load_manifest(args.manifest)

    if args.verify_tag is not None:
        tag_errs = verify_release_tag(args.verify_tag, args.repo_root, manifest)
        if tag_errs:
            for err in tag_errs:
                print(f"ERROR: {err}", file=sys.stderr)
            return 1
        print(f"Tag {args.verify_tag.strip()} matches workspace and texure-contract versions.")
        return 0

    if args.render_body:
        if not args.version or args.checksums_file is None:
            parser.error("--render-body requires --version and --checksums-file")
        template_text = args.template.read_text(encoding="utf-8")
        sha256sums = args.checksums_file.read_text(encoding="utf-8")
        rendered = render_release_body(template_text, args.version, sha256sums)
        if args.existing_body is not None:
            existing = args.existing_body.read_text(encoding="utf-8")
            rendered = merge_release_body(existing, rendered)
        if not rendered.endswith("\n"):
            rendered += "\n"
        if args.output is not None:
            args.output.parent.mkdir(parents=True, exist_ok=True)
            args.output.write_text(rendered, encoding="utf-8")
        else:
            sys.stdout.write(rendered)
        return 0

    report = evaluate_release_contract(args.repo_root, manifest)

    if args.json:
        print(
            json.dumps(
                {
                    "write_first": report.write_first,
                    "passed": report.passed,
                    "checks": report.checks,
                },
                indent=2,
            )
        )
    else:
        print(f"Release contract check (write_first={report.write_first}):")
        for name, errs in report.checks.items():
            status = "PASS" if not errs else "FAIL"
            print(f"  [{status}] {name}")
            for err in errs:
                print(f"         - {err}")

    return 0 if report.passed else 1


if __name__ == "__main__":
    raise SystemExit(main())
