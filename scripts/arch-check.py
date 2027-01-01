#!/usr/bin/env python3
"""Deterministic codebase structure map and incremental architecture checker.

Usage:
    python3 scripts/arch-check.py [--root DIR] [--check | --update | --diff]

Checks:
  - Discovers top-level subsystems, child modules, file counts, and LOC under src/**/*.rs
  - Enforces ARCH-R04 line ceilings (soft warning > 1000, hard failure > 1200)
  - Builds internal crate:: module dependency graph (comments and string literals ignored)
  - Enforces layer-DAG rules matching tests/phase64_layer_dag.rs
  - Verifies docs/architecture/module-map.json and the bounded ARCH-MAP block in
    docs/CODEBASE_MAP.md match live src/ state
"""

from __future__ import annotations

import argparse
import json
import os
import re
import sys
from collections import defaultdict
from pathlib import Path
from typing import Any

SCHEMA_VERSION = 1
SOFT_LINE_LIMIT = 1000
HARD_LINE_LIMIT = 1200

MARKER_START = "<!-- ARCH-MAP:START -->"
MARKER_END = "<!-- ARCH-MAP:END -->"

MODULE_MAP_REL = Path("docs/architecture/module-map.json")
CODEBASE_MAP_REL = Path("docs/CODEBASE_MAP.md")

# Keep aligned with tests/phase64_layer_dag.rs.
LEAF_MODULES: tuple[str, ...] = ("traffic",)
CONFIG_ROOT_FILE = "config/mod.rs"
CONFIG_ROOT_FORBIDDEN: tuple[str, ...] = ("traffic",)
FORBIDDEN_IMPORTS: dict[str, tuple[str, ...]] = {
    "pane": ("api", "config", "ui", "wm"),
    "pty": ("api", "pane", "ui", "vt", "wm"),
    "vt": ("api", "pane", "ui", "wm"),
}

CRATE_PATH_RE = re.compile(r"\bcrate::([A-Za-z_][A-Za-z0-9_]*)")


def _is_ident_char(ch: str) -> bool:
    return ch.isalnum() or ch == "_"


def strip_rust_comments_and_strings(text: str) -> list[tuple[int, str]]:
    """Strip Rust comments and string/char literals while preserving line numbers."""
    out: list[str] = []
    n = len(text)
    i = 0
    while i < n:
        ch = text[i]
        nxt = text[i + 1] if i + 1 < n else ""

        # Line comment: skip until newline.
        if ch == "/" and nxt == "/":
            i += 2
            while i < n and text[i] != "\n":
                i += 1
            continue

        # Nested block comment: /* ... */.
        if ch == "/" and nxt == "*":
            depth = 1
            i += 2
            while i < n and depth > 0:
                if text[i] == "/" and i + 1 < n and text[i + 1] == "*":
                    depth += 1
                    i += 2
                elif text[i] == "*" and i + 1 < n and text[i + 1] == "/":
                    depth -= 1
                    i += 2
                else:
                    if text[i] == "\n":
                        out.append("\n")
                    i += 1
            out.append(" ")
            continue

        # Raw string literal: r#"..."#, br#"..."#, or cr#"..."#.
        if (ch == "r" or (ch in ("b", "c") and nxt == "r")) and (
            i == 0 or not _is_ident_char(text[i - 1])
        ):
            j = i + (2 if ch in ("b", "c") else 1)
            hashes = 0
            while j < n and text[j] == "#":
                hashes += 1
                j += 1
            if j < n and text[j] == '"':
                i = j + 1
                end_seq = '"' + ("#" * hashes)
                while i < n:
                    if text.startswith(end_seq, i):
                        i += len(end_seq)
                        break
                    if text[i] == "\n":
                        out.append("\n")
                    i += 1
                out.append(" ")
                continue

        # Normal or byte string literal: "..." / b"...".
        if ch == '"':
            i += 1
            while i < n:
                if text[i] == "\\":
                    if i + 1 < n and text[i + 1] == "\n":
                        out.append("\n")
                    i += 2
                    continue
                if text[i] == '"':
                    i += 1
                    break
                if text[i] == "\n":
                    out.append("\n")
                i += 1
            out.append(" ")
            continue

        # Char / byte literal (avoid consuming Rust lifetimes like 'a or 'static).
        if ch == "'":
            if i + 2 < n and text[i + 1] != "\\" and text[i + 1] != "\n" and text[i + 2] == "'":
                i += 3
                out.append(" ")
                continue
            if i + 1 < n and text[i + 1] == "\\":
                j = i + 2
                limit = min(n, i + 14)
                found_close = False
                while j < limit and text[j] != "\n":
                    if text[j] == "\\" and j + 1 < limit:
                        j += 2
                        continue
                    if text[j] == "'":
                        i = j + 1
                        out.append(" ")
                        found_close = True
                        break
                    j += 1
                if found_close:
                    continue

        out.append(ch)
        i += 1

    cleaned = "".join(out)
    return [(idx + 1, line) for idx, line in enumerate(cleaned.splitlines())]


def _count_lines(text: str) -> int:
    return len(text.splitlines())


def _canonical_json(data: dict[str, Any]) -> str:
    return json.dumps(data, indent=2, sort_keys=True) + "\n"


def _top_module_name(rel_to_src: Path) -> str:
    parts = rel_to_src.parts
    if len(parts) == 1:
        return parts[0][:-3]
    return parts[0]


def _classify_kind(has_root_file: bool, has_dir_files: bool) -> str:
    if has_root_file and has_dir_files:
        return "paired"
    if has_root_file:
        return "file"
    return "dir"


def _module_entry(name: str, rel_paths: set[str], has_root_file: bool) -> str:
    if has_root_file:
        return f"src/{name}.rs"
    mod_rs = f"{name}/mod.rs"
    if mod_rs in rel_paths:
        return f"src/{mod_rs}"
    return f"src/{name}"


def scan_repo(root: Path) -> dict[str, Any]:
    """Scan root/src/**/*.rs deterministically and return the module-map structure."""
    src_dir = root / "src"
    if not src_dir.is_dir():
        raise FileNotFoundError(f"missing src directory: {src_dir}")

    rs_files = sorted(
        (p for p in src_dir.rglob("*.rs") if p.is_file()),
        key=lambda p: p.relative_to(src_dir).as_posix(),
    )

    # First pass: collect file metadata grouped by top-level module.
    file_records: list[dict[str, Any]] = []
    mod_files: dict[str, list[dict[str, Any]]] = defaultdict(list)
    mod_rel_set: dict[str, set[str]] = defaultdict(set)

    for path in rs_files:
        rel_src = path.relative_to(src_dir)
        rel_src_str = rel_src.as_posix()
        rel_repo_str = path.relative_to(root).as_posix()
        top = _top_module_name(rel_src)
        text = path.read_text(encoding="utf-8", errors="replace")
        line_count = _count_lines(text)
        rec = {
            "path": path,
            "rel_src": rel_src,
            "rel_src_str": rel_src_str,
            "rel_repo_str": rel_repo_str,
            "top": top,
            "text": text,
            "lines": line_count,
        }
        file_records.append(rec)
        mod_files[top].append(rec)
        mod_rel_set[top].add(rel_src_str)

    known_modules = set(mod_files.keys())

    # Second pass: extract dependencies and check layer-DAG + line-budget rules.
    depends_on: dict[str, set[str]] = {m: set() for m in known_modules}
    depended_by: dict[str, set[str]] = {m: set() for m in known_modules}
    dag_violations: list[dict[str, Any]] = []
    soft_warnings: list[dict[str, Any]] = []
    hard_violations: list[dict[str, Any]] = []

    for rec in file_records:
        top = rec["top"]
        rel_src_str = rec["rel_src_str"]
        rel_repo_str = rec["rel_repo_str"]
        lines = rec["lines"]

        if lines > HARD_LINE_LIMIT:
            hard_violations.append({"file": rel_repo_str, "lines": lines, "module": top})
        elif lines > SOFT_LINE_LIMIT:
            soft_warnings.append({"file": rel_repo_str, "lines": lines, "module": top})

        for line_no, code_line in strip_rust_comments_and_strings(rec["text"]):
            for match in CRATE_PATH_RE.finditer(code_line):
                target = match.group(1)

                if top in LEAF_MODULES and target != top:
                    dag_violations.append(
                        {
                            "file": rel_repo_str,
                            "line": line_no,
                            "message": (
                                f"{rel_repo_str}:{line_no} imports crate::{target} "
                                f"outside leaf module `{top}`"
                            ),
                            "rule": "leaf-module",
                            "source": top,
                            "target": target,
                        }
                    )

                if rel_src_str == CONFIG_ROOT_FILE and target in CONFIG_ROOT_FORBIDDEN:
                    dag_violations.append(
                        {
                            "file": rel_repo_str,
                            "line": line_no,
                            "message": (
                                f"{rel_repo_str}:{line_no} imports crate::{target} "
                                f"(keep {CONFIG_ROOT_FILE} free of crate::{target})"
                            ),
                            "rule": "config-root-isolation",
                            "source": top,
                            "target": target,
                        }
                    )

                forbidden = FORBIDDEN_IMPORTS.get(top, ())
                if target in forbidden:
                    dag_violations.append(
                        {
                            "file": rel_repo_str,
                            "line": line_no,
                            "message": (
                                f"{rel_repo_str}:{line_no} violates layer DAG: "
                                f"`{top}` must not import crate::{target}"
                            ),
                            "rule": "layer-dag",
                            "source": top,
                            "target": target,
                        }
                    )

                if target in known_modules and target != top:
                    depends_on[top].add(target)
                    depended_by[target].add(top)

    # Deduplicate identical violation entries and sort deterministically.
    seen_violations: set[tuple[str, str, int, str]] = set()
    unique_dag: list[dict[str, Any]] = []
    for item in sorted(
        dag_violations,
        key=lambda v: (v["rule"], v["file"], v["line"], v["target"]),
    ):
        key = (item["rule"], item["file"], item["line"], item["target"])
        if key not in seen_violations:
            seen_violations.add(key)
            unique_dag.append(item)

    soft_warnings.sort(key=lambda w: w["file"])
    hard_violations.sort(key=lambda w: w["file"])

    # Build per-module summaries including immediate child modules.
    modules: list[dict[str, Any]] = []
    total_lines = 0
    for name in sorted(known_modules):
        recs = mod_files[name]
        rels = mod_rel_set[name]
        has_root_file = f"{name}.rs" in rels
        has_dir_files = any(len(r["rel_src"].parts) >= 2 for r in recs)
        mod_lines = sum(r["lines"] for r in recs)
        total_lines += mod_lines

        child_groups: dict[str, dict[str, Any]] = {}
        for r in recs:
            parts = r["rel_src"].parts
            if len(parts) < 2:
                continue
            if len(parts) == 2 and parts[1] == "mod.rs":
                continue
            c_name = parts[1][:-3] if len(parts) == 2 else parts[1]
            c_is_root_file = len(parts) == 2
            c_entry = child_groups.setdefault(
                c_name,
                {
                    "file_count": 0,
                    "has_dir_files": False,
                    "has_root_file": False,
                    "line_count": 0,
                },
            )
            c_entry["file_count"] += 1
            c_entry["line_count"] += r["lines"]
            if c_is_root_file:
                c_entry["has_root_file"] = True
            else:
                c_entry["has_dir_files"] = True

        child_modules = [
            {
                "file_count": info["file_count"],
                "kind": _classify_kind(info["has_root_file"], info["has_dir_files"]),
                "line_count": info["line_count"],
                "name": c_name,
            }
            for c_name, info in sorted(child_groups.items())
        ]

        mod_soft = [
            {"file": w["file"], "lines": w["lines"]}
            for w in soft_warnings
            if w["module"] == name
        ]
        mod_hard = [
            {"file": w["file"], "lines": w["lines"]}
            for w in hard_violations
            if w["module"] == name
        ]

        modules.append(
            {
                "child_modules": child_modules,
                "depended_by": sorted(depended_by[name]),
                "depends_on": sorted(depends_on[name]),
                "entry": _module_entry(name, rels, has_root_file),
                "file_count": len(recs),
                "hard_violations": mod_hard,
                "kind": _classify_kind(has_root_file, has_dir_files),
                "line_count": mod_lines,
                "name": name,
                "soft_warnings": mod_soft,
            }
        )

    return {
        "dag_violations": unique_dag,
        "hard_violations": [{"file": v["file"], "lines": v["lines"]} for v in hard_violations],
        "layer_rules": {
            "config_root_file": f"src/{CONFIG_ROOT_FILE}",
            "config_root_forbidden": sorted(CONFIG_ROOT_FORBIDDEN),
            "forbidden_imports": {k: sorted(v) for k, v in sorted(FORBIDDEN_IMPORTS.items())},
            "leaf_modules": sorted(LEAF_MODULES),
        },
        "limits": {
            "hard_lines": HARD_LINE_LIMIT,
            "soft_lines": SOFT_LINE_LIMIT,
        },
        "modules": modules,
        "schema_version": SCHEMA_VERSION,
        "soft_warnings": [{"file": v["file"], "lines": v["lines"]} for v in soft_warnings],
        "summary": {
            "cross_module_edge_count": sum(len(m["depends_on"]) for m in modules),
            "dag_violation_count": len(unique_dag),
            "file_count": len(file_records),
            "hard_violation_count": len(hard_violations),
            "module_count": len(modules),
            "soft_warning_count": len(soft_warnings),
            "total_lines": total_lines,
        },
    }


def _budget_badge(mod: dict[str, Any]) -> str:
    if mod["hard_violations"]:
        return f"FAIL ({len(mod['hard_violations'])})"
    if mod["soft_warnings"]:
        return f"WARN ({len(mod['soft_warnings'])})"
    return "OK"


def render_markdown_section(data: dict[str, Any]) -> str:
    """Render deterministic Markdown content placed between ARCH-MAP markers."""
    s = data["summary"]
    limits = data["limits"]
    lines: list[str] = [
        "### Live Snapshot Summary",
        "",
        "| Metric | Value |",
        "| --- | ---: |",
        f"| Top-level modules | {s['module_count']} |",
        f"| Rust source files (`src/**/*.rs`) | {s['file_count']} |",
        f"| Total lines of code | {s['total_lines']:,} |",
        f"| Cross-module dependency edges (`crate::`) | {s['cross_module_edge_count']} |",
        f"| Soft-limit warnings (`> {limits['soft_lines']}` LOC) | {s['soft_warning_count']} |",
        f"| Hard-limit violations (`> {limits['hard_lines']}` LOC) | {s['hard_violation_count']} |",
        f"| Layer-DAG violations | {s['dag_violation_count']} |",
        "",
        "### Top-Level Module Inventory",
        "",
        "| Module | Kind | Entry | Files | LOC | Children | Budget | Fan-out | Fan-in |",
        "| --- | --- | --- | ---: | ---: | ---: | --- | ---: | ---: |",
    ]

    for m in data["modules"]:
        lines.append(
            f"| `{m['name']}` | {m['kind']} | `{m['entry']}` | {m['file_count']} "
            f"| {m['line_count']:,} | {len(m['child_modules'])} | {_budget_badge(m)} "
            f"| {len(m['depends_on'])} | {len(m['depended_by'])} |"
        )

    lines.extend(["", "### Directory & Paired Submodule Breakdown", ""])
    dir_mods = [m for m in data["modules"] if m["child_modules"]]
    if not dir_mods:
        lines.append("No directory or paired submodules discovered.")
    else:
        lines.append("| Parent | Sub-dirs | Flat child files | Largest child (LOC) |")
        lines.append("| --- | --- | ---: | --- |")
        for m in dir_mods:
            sub_dirs = [c for c in m["child_modules"] if c["kind"] in ("dir", "paired")]
            flat_count = sum(1 for c in m["child_modules"] if c["kind"] == "file")
            largest = max(m["child_modules"], key=lambda c: (c["line_count"], c["name"]))
            sub_label = ", ".join(f"`{c['name']}` ({c['file_count']})" for c in sub_dirs) or "-"
            lines.append(
                f"| `{m['name']}` | {sub_label} | {flat_count} "
                f"| `{largest['name']}` ({largest['line_count']:,}) |"
            )

    lines.extend(
        [
            "",
            f"### Line-Budget Watchlist (`> {limits['soft_lines']}` / `> {limits['hard_lines']}` LOC)",
            "",
        ]
    )
    watchlist: list[tuple[str, int, str]] = []
    for item in data["hard_violations"]:
        watchlist.append((item["file"], item["lines"], f"FAIL (> {limits['hard_lines']})"))
    for item in data["soft_warnings"]:
        watchlist.append((item["file"], item["lines"], f"WARN (> {limits['soft_lines']})"))
    watchlist.sort(key=lambda t: (-t[1], t[0]))

    if not watchlist:
        lines.append("All files are within the soft line budget.")
    else:
        lines.append("| File | LOC | Status |")
        lines.append("| --- | ---: | --- |")
        for fpath, floc, status in watchlist:
            lines.append(f"| `{fpath}` | {floc:,} | {status} |")

    lines.extend(["", "### Cross-Module Dependency Summary", ""])
    lines.append("| Module | Depends on (`crate::`) | Depended by |")
    lines.append("| --- | --- | --- |")
    for m in data["modules"]:
        deps = ", ".join(f"`{d}`" for d in m["depends_on"]) or "-"
        rdeps = ", ".join(f"`{d}`" for d in m["depended_by"]) or "-"
        lines.append(f"| `{m['name']}` | {deps} | {rdeps} |")

    lines.extend(["", "### Layer-DAG Compliance", ""])
    if not data["dag_violations"]:
        lines.append("PASS — no layer-DAG violations detected.")
    else:
        lines.append("| Rule | File | Line | Message |")
        lines.append("| --- | --- | ---: | --- |")
        for v in data["dag_violations"]:
            lines.append(f"| `{v['rule']}` | `{v['file']}` | {v['line']} | {v['message']} |")

    return "\n".join(lines)


def _extract_bounded_section(text: str) -> tuple[int, int, str] | None:
    """Return (content_start, content_end, content) if whole-line markers appear once in order."""
    start_matches = list(re.finditer(rf"^{re.escape(MARKER_START)}$", text, re.MULTILINE))
    end_matches = list(re.finditer(rf"^{re.escape(MARKER_END)}$", text, re.MULTILINE))
    if len(start_matches) != 1 or len(end_matches) != 1:
        return None
    start_match = start_matches[0]
    end_match = end_matches[0]
    if end_match.start() <= start_match.end():
        return None
    return start_match.end(), end_match.start(), text[start_match.end() : end_match.start()]


def _replace_bounded_section(text: str, body: str) -> str:
    found = _extract_bounded_section(text)
    if found is None:
        raise ValueError(
            f"expected exactly one ordered {MARKER_START} ... {MARKER_END} block"
        )
    body_start, end_idx, _ = found
    return text[:body_start] + "\n" + body + "\n" + text[end_idx:]


def _compute_diff_lines(old: dict[str, Any], new: dict[str, Any]) -> list[str]:
    """Compute compact deterministic structural diff lines between old and new maps."""
    lines: list[str] = []
    old_mods = {m["name"]: m for m in old.get("modules", [])}
    new_mods = {m["name"]: m for m in new.get("modules", [])}

    added_mods = sorted(new_mods.keys() - old_mods.keys())
    removed_mods = sorted(old_mods.keys() - new_mods.keys())
    for name in added_mods:
        m = new_mods[name]
        lines.append(f"+ module {name} ({m['file_count']} files, {m['line_count']} LOC)")
    for name in removed_mods:
        m = old_mods[name]
        lines.append(f"- module {name} ({m['file_count']} files, {m['line_count']} LOC)")

    for name in sorted(old_mods.keys() & new_mods.keys()):
        om = old_mods[name]
        nm = new_mods[name]
        loc_delta = nm["line_count"] - om["line_count"]
        file_delta = nm["file_count"] - om["file_count"]
        if loc_delta != 0 or file_delta != 0:
            lines.append(
                f"~ module {name}: files {om['file_count']}->{nm['file_count']} "
                f"({file_delta:+d}), LOC {om['line_count']}->{nm['line_count']} ({loc_delta:+d})"
            )
        old_children = {c["name"] for c in om.get("child_modules", [])}
        new_children = {c["name"] for c in nm.get("child_modules", [])}
        for c in sorted(new_children - old_children):
            lines.append(f"  + child {name}::{c}")
        for c in sorted(old_children - new_children):
            lines.append(f"  - child {name}::{c}")

    # Line-budget crossings.
    old_soft = {w["file"] for w in old.get("soft_warnings", [])}
    new_soft = {w["file"] for w in new.get("soft_warnings", [])}
    old_hard = {w["file"] for w in old.get("hard_violations", [])}
    new_hard = {w["file"] for w in new.get("hard_violations", [])}
    soft_lim = new["limits"]["soft_lines"]
    hard_lim = new["limits"]["hard_lines"]

    for f in sorted(new_hard - old_hard):
        lines.append(f"! budget {f}: crossed HARD limit (>{hard_lim} LOC)")
    for f in sorted(old_hard - new_hard):
        lines.append(f"= budget {f}: dropped below HARD limit (<={hard_lim} LOC)")
    for f in sorted((new_soft - old_soft) - new_hard):
        lines.append(f"! budget {f}: crossed SOFT limit (>{soft_lim} LOC)")
    for f in sorted((old_soft - new_soft) - new_hard):
        lines.append(f"= budget {f}: dropped below SOFT limit (<={soft_lim} LOC)")

    # Cross-module dependency edge changes.
    old_edges = {
        (m["name"], dst) for m in old.get("modules", []) for dst in m.get("depends_on", [])
    }
    new_edges = {
        (m["name"], dst) for m in new.get("modules", []) for dst in m.get("depends_on", [])
    }
    for src, dst in sorted(new_edges - old_edges):
        forbidden = dst in FORBIDDEN_IMPORTS.get(src, ()) or (
            src in LEAF_MODULES and dst != src
        )
        tag = " [DAG VIOLATION]" if forbidden else ""
        lines.append(f"+ edge {src} -> {dst}{tag}")
    for src, dst in sorted(old_edges - new_edges):
        lines.append(f"- edge {src} -> {dst}")

    # DAG violation changes.
    old_dag = {v["message"] for v in old.get("dag_violations", [])}
    new_dag = {v["message"] for v in new.get("dag_violations", [])}
    for msg in sorted(new_dag - old_dag):
        lines.append(f"! dag {msg}")
    for msg in sorted(old_dag - new_dag):
        lines.append(f"= dag resolved: {msg}")

    return lines


def _print_warnings_and_hard_errors(data: dict[str, Any]) -> bool:
    """Print soft warnings and hard/DAG errors; return True if any hard error exists."""
    failed = False
    for v in data["dag_violations"]:
        print(f"error: {v['message']}")
        failed = True
    hard_lim = data["limits"]["hard_lines"]
    for v in data["hard_violations"]:
        print(f"error: {v['file']} has {v['lines']} lines (exceeds hard limit {hard_lim})")
        failed = True
    soft_lim = data["limits"]["soft_lines"]
    for w in data["soft_warnings"]:
        print(f"warning: {w['file']} has {w['lines']} lines (exceeds soft limit {soft_lim})")
    return failed


# Commands reach an executor only through `WindowManager::apply`, which holds the API gate.
# Executor name -> the (file, enclosing fn) pairs allowed to call it outside tests.
PINNED_CALLS: dict[str, tuple[tuple[str, str], ...]] = {
    "execute_wm_colon_command": (
        ("src/wm/mod.rs", "apply"),
        ("src/colon_command/execute_wm.rs", "execute_wm_colon_command"),
    ),
    "execute_colon_command": (
        ("src/colon_command/execute_wm.rs", "execute_wm_colon_command"),
        ("src/colon_command/execute.rs", "execute_colon_command"),
        ("src/input/mod.rs", "run_pane_command"),
    ),
    "execute_session_command": (("src/colon_command/execute_wm.rs", "execute_wm_colon_command"),),
    "apply_restore_op": (("src/colon_command/execute_wm.rs", "execute_wm_colon_command"),),
    "script_studio_apply": (("src/colon_command/execute_wm.rs", "execute_wm_colon_command"),),
    "apply_dispatch_action": (("src/wm/mod.rs", "apply"),),
    "execute_web_open_external": (
        ("src/colon_command/execute_wm.rs", "execute_wm_colon_command"),
        # Refuses an API-origin caller itself (`api_path_blind`); `explorer.open` also asks first.
        ("src/wm/explorer_graph.rs", "explorer_open"),
    ),
    # `director_apply` asks the write gate itself, at its top, so every caller below is covered there.
    "director_apply": (
        ("src/colon_command/execute_director.rs", "execute_director"),
        ("src/colon_command/execute_find.rs", "jump_director"),
        ("src/input/director_console.rs", "handle_director_console_key"),
        ("src/input/director_learning_keys.rs", "run_console_cmd"),
        ("src/wm/director/learning_ops.rs", "director_auto_evaluate"),
    ),
    # Runs a pane-level command with no window manager: while an API key is handled the pane
    # collects instead, and `dispatch_pane_key` sends what it collected to `apply`.
    "run_pane_command": (
        ("src/input/mod.rs", "handle_command_prompt_key"),
        ("src/input/mod.rs", "handle_pane_alt_or_fkey_shortcut"),
    ),
    # The pane key router: `dispatch_pane_key` sets the collector around it; the copy-mode
    # fall-through is already inside that call.
    "handle_key_event": (
        ("src/input/mod.rs", "dispatch_pane_key"),
        ("src/input/copy_mode_keys.rs", "handle_copy_mode_key"),
    ),
    # Bytes leave a pane only through `write_to_pty`, which asks the pane checks for API callers.
    "write_bytes": (("src/pane/scroll.rs", "write_to_pty"),),
    "push_input": (("src/pane/transport.rs", "write_bytes"),),
    # Answers to the child's own terminal queries, never caller text.
    "send_query_reply": (
        ("src/pane/mod.rs", "process_pty_output"),
        ("src/pane/scroll.rs", "flush_query_responses"),
    ),
    "set_api_gate": (("src/wm/script_studio.rs", "sync_api_write_gate"),),
    # The only way past the password prompt: an `allow_echo_lock` parameter (or `force_echo_lock`),
    # and a person's own keystrokes from an attach client.
    "waive_echo_lock": (
        ("src/api/rpc_dispatch.rs", "dispatch_in_request"),
        ("src/api/rpc_agent_ctl.rs", "rpc_agent_prompt"),
        ("src/api/rpc_agent_ctl.rs", "rpc_pane_send"),
        ("src/api/rpc_agent_ctl.rs", "rpc_send_raw_bytes"),
        ("src/wm/agents_hud.rs", "agent_approve_pane"),
        ("src/wm/director/apply.rs", "send_unblock_payload"),
        ("src/wm/pane_input.rs", "pane_input_bytes"),
        ("src/wm/pane_input.rs", "pane_input_bytes_in_session"),
    ),
}

CFG_TEST_RE = re.compile(r"#!?\[cfg\((?:test|all\(test\b[^\]]*)\)\]")
CFG_TEST_MOD_RE = re.compile(
    r"#\[cfg\((?:test|all\(test\b[^\]]*)\)\]\s*(?:#\[[^\]]*\]\s*)*(?:pub(?:\([^)]*\))?\s+)?mod\s+(\w+)\s*;"
)
MOD_DECL_RE = re.compile(r"\bmod\s+(\w+)\s*;")
PATH_MOD_RE = re.compile(r'#\[path\s*=\s*"([^"]+)"\]\s*(?:#\[[^\]]*\]\s*)*(?:pub(?:\([^)]*\))?\s+)?mod\s+(\w+)\s*;')
ITEM_START_RE = re.compile(
    r"\s*(?:#\[[^\]]*\]\s*)*(?:pub(?:\([^)]*\))?\s+)?(?:fn|struct|enum|union|impl|mod|trait|use|static|const|type|unsafe|async|extern|let|macro_rules)\b"
)
PIN_TOKEN_RE = re.compile(r"\buse\b[^;]*;|\bfn\s+(\w+)|[A-Za-z_]\w*|[{}()\[\];]")


def _blank_test_items(code: str) -> str:
    """Blank every `#[cfg(test)]` item (braced or `;`-ended, or a field / variant / match arm
    ending at its `,` or the closing brace around it), keeping line numbers."""
    while (m := CFG_TEST_RE.search(code)) is not None:
        i, braces, other = m.end(), 0, 0
        is_item = ITEM_START_RE.match(code, i) is not None
        if m.group(0).startswith("#!"):
            i = len(code)
        while i < len(code):
            ch = code[i]
            if ch == "}" and braces == 0:
                break
            i += 1
            if ch in "([":
                other += 1
            elif ch in ")]":
                other -= 1
            elif ch == "{":
                braces += 1
            elif ch == "}":
                braces -= 1
                if braces == 0:
                    if not is_item and code[i:].lstrip().startswith(","):
                        i = code.index(",", i) + 1
                    break
            elif braces == 0 and other == 0 and (ch == ";" or (ch == "," and not is_item)):
                break
        code = code[: m.start()] + "\n" * code.count("\n", m.start(), i) + code[i:]
    return code


def _module_files(path: Path, raw: str, name: str) -> list[Path]:
    """Where `mod name;` in `path` can live."""
    for target, declared in PATH_MOD_RE.findall(raw):
        if declared == name:
            return [Path(os.path.normpath(path.parent / target))]
    base = path.parent if path.name in ("mod.rs", "lib.rs", "main.rs") else path.with_suffix("")
    return [base / f"{name}.rs", base / name / "mod.rs"]


def pinned_call_violations(root: Path) -> list[str]:
    """Non-test uses of a pinned executor outside the functions allowed to call it."""
    src_dir = root / "src"
    codes: dict[str, str] = {}
    raws: dict[Path, str] = {}
    test_files: set[Path] = set()
    for path in sorted(src_dir.rglob("*.rs")):
        text = path.read_text(encoding="utf-8", errors="replace")
        code = "\n".join(line for _, line in strip_rust_comments_and_strings(text))
        raws[path] = text
        codes[path.relative_to(root).as_posix()] = code
        # A file is test-only when its `mod` line says so, whatever the file is called.
        for name in CFG_TEST_MOD_RE.findall(code):
            test_files.update(_module_files(path, text, name))
    pending_files = list(test_files)
    while pending_files:  # modules a test-only file declares are test-only too
        path = pending_files.pop()
        if path not in raws:
            continue
        for name in MOD_DECL_RE.findall(codes[path.relative_to(root).as_posix()]):
            for child in _module_files(path, raws[path], name):
                if child not in test_files:
                    test_files.add(child)
                    pending_files.append(child)

    found: list[str] = []
    for rel, code in codes.items():
        if root / rel in test_files:
            continue
        code = _blank_test_items(code)
        fns: list[str] = []  # enclosing fn per open brace
        pending, nest = "", 0
        for m in PIN_TOKEN_RE.finditer(code):
            tok = m.group(0)
            if m.group(1):
                pending = m.group(1)
            elif tok in "([":
                nest += 1
            elif tok in ")]":
                nest -= 1
            elif tok == "{":
                fns.append(pending or (fns[-1] if fns else ""))
                pending = ""
            elif tok == "}":
                if fns:
                    fns.pop()
            elif tok == ";":
                if nest == 0:
                    pending = ""
            else:
                names = [n for n in PINNED_CALLS if n == tok]
                if tok.startswith("use"):  # a plain import is fine; a rename would hide calls
                    names = [n for n in PINNED_CALLS if re.search(rf"\b{n}\s+as\b", tok)]
                for name in names:
                    where = fns[-1] if fns else ""
                    if (rel, where) not in PINNED_CALLS[name]:
                        line = code.count("\n", 0, m.start()) + 1
                        found.append(
                            f"{rel}:{line} uses {name} in `{where or '<module>'}`: "
                            "run commands through WindowManager::apply; pane bytes through write_to_pty "
                            "(see PINNED_CALLS)"
                        )
    return found


def cmd_check(root: Path) -> int:
    live = scan_repo(root)
    map_path = root / MODULE_MAP_REL
    md_path = root / CODEBASE_MAP_REL
    failed = False

    if not map_path.is_file():
        print(
            f"error: missing {MODULE_MAP_REL.as_posix()}; "
            "run: python3 scripts/arch-check.py --update"
        )
        failed = True
    else:
        raw_stored = map_path.read_text(encoding="utf-8")
        try:
            stored = json.loads(raw_stored)
        except json.JSONDecodeError as exc:
            print(
                f"error: invalid JSON in {MODULE_MAP_REL.as_posix()}: {exc}; "
                "run: python3 scripts/arch-check.py --update"
            )
            failed = True
        else:
            if not isinstance(stored, dict):
                print(
                    f"error: expected JSON object in {MODULE_MAP_REL.as_posix()}; "
                    "run: python3 scripts/arch-check.py --update"
                )
                failed = True
            elif _canonical_json(stored) != _canonical_json(live):
                print(
                    f"error: {MODULE_MAP_REL.as_posix()} is out of date; "
                    "run: python3 scripts/arch-check.py --update"
                )
                for diff_line in _compute_diff_lines(stored, live)[:25]:
                    print(f"error: drift {diff_line}")
                failed = True

    if not md_path.is_file():
        print(
            f"error: missing {CODEBASE_MAP_REL.as_posix()}; "
            "run: python3 scripts/arch-check.py --update"
        )
        failed = True
    else:
        md_text = md_path.read_text(encoding="utf-8")
        found = _extract_bounded_section(md_text)
        if found is None:
            print(
                f"error: {CODEBASE_MAP_REL.as_posix()} missing ordered "
                f"{MARKER_START} ... {MARKER_END} markers"
            )
            failed = True
        else:
            _, _, current_body = found
            expected_body = render_markdown_section(live)
            if current_body.strip("\n") != expected_body.strip("\n"):
                print(
                    f"error: {CODEBASE_MAP_REL.as_posix()} generated section is out of date; "
                    "run: python3 scripts/arch-check.py --update"
                )
                failed = True

    if _print_warnings_and_hard_errors(live):
        failed = True
    for message in pinned_call_violations(root):
        print(f"error: {message}")
        failed = True

    s = live["summary"]
    status = "FAIL" if failed else "PASS"
    print(
        f"{status} arch: {s['module_count']} modules, {s['file_count']} files, "
        f"{s['total_lines']} lines, {s['soft_warning_count']} warn, "
        f"{s['hard_violation_count']} hard, {s['dag_violation_count']} dag"
    )
    return 1 if failed else 0


def cmd_update(root: Path) -> int:
    live = scan_repo(root)
    map_path = root / MODULE_MAP_REL
    md_path = root / CODEBASE_MAP_REL

    map_path.parent.mkdir(parents=True, exist_ok=True)
    map_path.write_text(_canonical_json(live), encoding="utf-8")

    if not md_path.is_file():
        print(
            f"error: missing {CODEBASE_MAP_REL.as_posix()} template with "
            f"{MARKER_START} ... {MARKER_END} markers"
        )
        return 1

    md_text = md_path.read_text(encoding="utf-8")
    try:
        updated_md = _replace_bounded_section(md_text, render_markdown_section(live))
    except ValueError as exc:
        print(f"error: {CODEBASE_MAP_REL.as_posix()}: {exc}")
        return 1
    md_path.write_text(updated_md, encoding="utf-8")

    failed = _print_warnings_and_hard_errors(live)
    s = live["summary"]
    status = "FAIL" if failed else "UPDATED"
    print(
        f"{status} arch: {s['module_count']} modules, {s['file_count']} files, "
        f"{s['total_lines']} lines, {s['soft_warning_count']} warn, "
        f"{s['hard_violation_count']} hard, {s['dag_violation_count']} dag"
    )
    return 1 if failed else 0


def cmd_diff(root: Path) -> int:
    map_path = root / MODULE_MAP_REL
    if not map_path.is_file():
        print(
            f"error: missing {MODULE_MAP_REL.as_posix()}; "
            "run: python3 scripts/arch-check.py --update"
        )
        return 1
    stored = json.loads(map_path.read_text(encoding="utf-8"))
    if not isinstance(stored, dict):
        print(
            f"error: expected JSON object in {MODULE_MAP_REL.as_posix()}; "
            "run: python3 scripts/arch-check.py --update"
        )
        return 1
    live = scan_repo(root)
    diff_lines = _compute_diff_lines(stored, live)
    if not diff_lines:
        print("no structural diff")
    else:
        for line in diff_lines:
            print(line)
    return 0


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(
        description="Deterministic codebase structure map and incremental architecture checker."
    )
    parser.add_argument(
        "--root",
        type=Path,
        default=Path(__file__).resolve().parent.parent,
        help="Repository root directory (default: parent of scripts/).",
    )
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--check", action="store_true", help="Verify map and rules (default).")
    mode.add_argument("--update", action="store_true", help="Regenerate map and doc section.")
    mode.add_argument("--diff", action="store_true", help="Print structural diff vs stored map.")
    args = parser.parse_args(argv)

    root = args.root.resolve()
    try:
        if args.update:
            return cmd_update(root)
        if args.diff:
            return cmd_diff(root)
        return cmd_check(root)
    except FileNotFoundError as exc:
        print(f"error: {exc}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    raise SystemExit(main())
