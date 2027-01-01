#!/usr/bin/env python3
"""Unit tests for scripts/arch-check.py."""

from __future__ import annotations

import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parent.parent.parent
SCRIPT = REPO_ROOT / "scripts" / "arch-check.py"

MARKER_START = "<!-- ARCH-MAP:START -->"
MARKER_END = "<!-- ARCH-MAP:END -->"


def run_arch_check(root: Path, *args: str) -> subprocess.CompletedProcess[str]:
    return subprocess.run(
        [sys.executable, str(SCRIPT), "--root", str(root), *args],
        capture_output=True,
        text=True,
        check=False,
    )


def create_fixture(base: Path) -> Path:
    (base / "src" / "traffic").mkdir(parents=True)
    (base / "src" / "config").mkdir(parents=True)
    (base / "src" / "pty").mkdir(parents=True)
    (base / "src" / "vt").mkdir(parents=True)
    (base / "src" / "pane").mkdir(parents=True)
    (base / "src" / "wm").mkdir(parents=True)
    (base / "docs" / "architecture").mkdir(parents=True)

    (base / "src" / "lib.rs").write_text(
        "pub mod config;\npub mod pane;\npub mod pty;\npub mod traffic;\npub mod vt;\npub mod wm;\n",
        encoding="utf-8",
    )
    (base / "src" / "traffic" / "mod.rs").write_text(
        "pub mod types;\npub fn tick() { crate::traffic::types::ok(); }\n",
        encoding="utf-8",
    )
    (base / "src" / "traffic" / "types.rs").write_text("pub fn ok() {}\n", encoding="utf-8")
    (base / "src" / "config" / "mod.rs").write_text(
        "// crate::traffic is mentioned only in a comment\npub mod traffic;\n",
        encoding="utf-8",
    )
    (base / "src" / "config" / "traffic.rs").write_text(
        "pub fn apply() { crate::traffic::tick(); }\n",
        encoding="utf-8",
    )
    (base / "src" / "pty" / "mod.rs").write_text(
        'pub fn read() { let _s = "crate::wm"; crate::traffic::tick(); }\n',
        encoding="utf-8",
    )
    (base / "src" / "vt" / "mod.rs").write_text(
        "pub fn step() { crate::pty::read(); crate::traffic::tick(); }\n",
        encoding="utf-8",
    )
    (base / "src" / "pane" / "mod.rs").write_text(
        "pub fn render<'a>(s: &'a str) -> &'a str { crate::vt::step(); s }\n",
        encoding="utf-8",
    )
    (base / "src" / "wm" / "mod.rs").write_text(
        "pub fn run() { let _ = crate::pane::render(\"ok\"); }\n",
        encoding="utf-8",
    )
    (base / "docs" / "CODEBASE_MAP.md").write_text(
        "# Hand Title\n\n"
        "Intro paragraph preserved verbatim.\n\n"
        f"{MARKER_START}\n"
        "placeholder\n"
        f"{MARKER_END}\n\n"
        "Footer paragraph preserved verbatim.\n",
        encoding="utf-8",
    )
    return base


class ArchCheckTests(unittest.TestCase):
    def test_real_repo_check_passes(self) -> None:
        proc = run_arch_check(REPO_ROOT, "--check")
        self.assertEqual(proc.returncode, 0, msg=proc.stdout + proc.stderr)
        self.assertIn("PASS arch:", proc.stdout)

    def test_update_preserves_narrative_and_restores_check(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = create_fixture(Path(tmp))
            proc = run_arch_check(root, "--update")
            self.assertEqual(proc.returncode, 0, msg=proc.stdout + proc.stderr)

            md_text = (root / "docs" / "CODEBASE_MAP.md").read_text(encoding="utf-8")
            self.assertIn("Intro paragraph preserved verbatim.", md_text)
            self.assertIn("Footer paragraph preserved verbatim.", md_text)
            self.assertNotIn("placeholder", md_text)

            data = json.loads((root / "docs" / "architecture" / "module-map.json").read_text())
            self.assertEqual(data["summary"]["dag_violation_count"], 0)
            self.assertEqual(data["summary"]["hard_violation_count"], 0)
            # Comments and string literals must not create false dependencies.
            pty_mod = next(m for m in data["modules"] if m["name"] == "pty")
            self.assertEqual(pty_mod["depends_on"], ["traffic"])

            check = run_arch_check(root, "--check")
            self.assertEqual(check.returncode, 0, msg=check.stdout + check.stderr)
            self.assertIn("PASS arch:", check.stdout)

            # Re-running update produces byte-identical JSON and Markdown.
            before_json = (root / "docs" / "architecture" / "module-map.json").read_text()
            before_md = (root / "docs" / "CODEBASE_MAP.md").read_text()
            run_arch_check(root, "--update")
            self.assertEqual(
                before_json, (root / "docs" / "architecture" / "module-map.json").read_text()
            )
            self.assertEqual(before_md, (root / "docs" / "CODEBASE_MAP.md").read_text())

    def test_detects_stale_and_missing_module_drift(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = create_fixture(Path(tmp))
            self.assertEqual(run_arch_check(root, "--update").returncode, 0)

            # Add a new module without regenerating.
            (root / "src" / "extra.rs").write_text("pub fn hi() {}\n", encoding="utf-8")
            check = run_arch_check(root, "--check")
            self.assertNotEqual(check.returncode, 0)
            self.assertIn("scripts/arch-check.py --update", check.stdout)
            self.assertIn("+ module extra", check.stdout)

            # Diff reports added module; update restores PASS.
            diff = run_arch_check(root, "--diff")
            self.assertEqual(diff.returncode, 0)
            self.assertIn("+ module extra", diff.stdout)
            self.assertEqual(run_arch_check(root, "--update").returncode, 0)
            self.assertEqual(run_arch_check(root, "--check").returncode, 0)

            # Remove the module without regenerating.
            (root / "src" / "extra.rs").unlink()
            check_rm = run_arch_check(root, "--check")
            self.assertNotEqual(check_rm.returncode, 0)
            self.assertIn("- module extra", check_rm.stdout)

    def test_detects_forbidden_layer_imports(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = create_fixture(Path(tmp))
            self.assertEqual(run_arch_check(root, "--update").returncode, 0)

            # Break traffic leaf rule, config/mod.rs isolation, and pty upward import rule.
            (root / "src" / "traffic" / "mod.rs").write_text(
                "pub fn bad() { crate::wm::run(); }\n",
                encoding="utf-8",
            )
            (root / "src" / "config" / "mod.rs").write_text(
                "pub fn bad() { crate::traffic::tick(); }\n",
                encoding="utf-8",
            )
            (root / "src" / "pty" / "mod.rs").write_text(
                "pub fn bad() { crate::wm::run(); }\n",
                encoding="utf-8",
            )

            proc = run_arch_check(root, "--check")
            self.assertNotEqual(proc.returncode, 0)
            self.assertIn("outside leaf module `traffic`", proc.stdout)
            self.assertIn("keep config/mod.rs free of crate::traffic", proc.stdout)
            self.assertIn("`pty` must not import crate::wm", proc.stdout)

    def test_detects_over_1200_line_file(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = create_fixture(Path(tmp))
            self.assertEqual(run_arch_check(root, "--update").returncode, 0)

            big = root / "src" / "wm" / "huge.rs"
            big.write_text("\n".join(f"pub const X_{i}: i32 = {i};" for i in range(1201)) + "\n")

            proc = run_arch_check(root, "--check")
            self.assertNotEqual(proc.returncode, 0)
            self.assertIn("src/wm/huge.rs has 1201 lines", proc.stdout)

            diff = run_arch_check(root, "--diff")
            self.assertEqual(diff.returncode, 0)
            self.assertIn("crossed HARD limit", diff.stdout)
            self.assertIn("~ module wm:", diff.stdout)

    def test_diff_reports_grown_module_and_new_edge(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = create_fixture(Path(tmp))
            self.assertEqual(run_arch_check(root, "--update").returncode, 0)

            self.assertEqual(run_arch_check(root, "--diff").stdout.strip(), "no structural diff")

            (root / "src" / "wm" / "mod.rs").write_text(
                "pub fn run() {\n    let _ = crate::pane::render(\"ok\");\n    crate::traffic::tick();\n}\n",
                encoding="utf-8",
            )
            diff = run_arch_check(root, "--diff")
            self.assertEqual(diff.returncode, 0)
            self.assertIn("~ module wm: files 1->1 (+0), LOC 1->4 (+3)", diff.stdout)
            self.assertIn("+ edge wm -> traffic", diff.stdout)

    def test_update_preserves_hand_edits_even_after_drift(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = create_fixture(Path(tmp))
            self.assertEqual(run_arch_check(root, "--update").returncode, 0)

            md_path = root / "docs" / "CODEBASE_MAP.md"
            md_text = md_path.read_text(encoding="utf-8")
            md_path.write_text(
                md_text.replace("placeholder", "never")
                + "\n## Extra Hand Note\nKept intact.\n",
                encoding="utf-8",
            )
            # Tamper inside markers -> check fails.
            tampered = md_path.read_text(encoding="utf-8").replace(
                "### Live Snapshot Summary", "### Stale Summary"
            )
            md_path.write_text(tampered, encoding="utf-8")
            self.assertNotEqual(run_arch_check(root, "--check").returncode, 0)

            # Update restores passing check while keeping extra hand note.
            self.assertEqual(run_arch_check(root, "--update").returncode, 0)
            final_md = md_path.read_text(encoding="utf-8")
            self.assertIn("## Extra Hand Note\nKept intact.", final_md)
            self.assertEqual(run_arch_check(root, "--check").returncode, 0)

    def test_inline_prose_marker_mentions_are_ignored(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = create_fixture(Path(tmp))
            md_path = root / "docs" / "CODEBASE_MAP.md"
            md_text = md_path.read_text(encoding="utf-8").replace(
                "Intro paragraph preserved verbatim.",
                f"Generated between `{MARKER_START}` and `{MARKER_END}`.",
            )
            md_path.write_text(md_text, encoding="utf-8")
            upd = run_arch_check(root, "--update")
            self.assertEqual(upd.returncode, 0, msg=upd.stdout + upd.stderr)
            self.assertIn(f"Generated between `{MARKER_START}` and `{MARKER_END}`.", md_path.read_text(encoding="utf-8"))
            chk = run_arch_check(root, "--check")
            self.assertEqual(chk.returncode, 0, msg=chk.stdout + chk.stderr)



class PinnedExecutorTests(unittest.TestCase):
    def test_executor_called_outside_apply_fails_and_test_code_is_ignored(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = create_fixture(Path(tmp))
            (root / "src" / "wm" / "mod.rs").write_text(
                "#[cfg(test)]\nmod helpers;\n"
                "use crate::colon_command::execute_wm_colon_command;\n"
                "pub fn apply() { execute_wm_colon_command(); }\n"
                "#[cfg(test)]\nmod t { fn x() { execute_wm_colon_command(); } }\n",
                encoding="utf-8",
            )
            (root / "src" / "wm" / "helpers.rs").write_text(
                "fn y() { execute_wm_colon_command(); }\n", encoding="utf-8"
            )
            run_arch_check(root, "--update")
            self.assertEqual(run_arch_check(root, "--check").returncode, 0)
            (root / "src" / "wm" / "menu.rs").write_text(
                "fn pick() { if true { execute_wm_colon_command(); } }\n", encoding="utf-8"
            )
            run_arch_check(root, "--update")
            res = run_arch_check(root, "--check")
            self.assertEqual(res.returncode, 1)
            self.assertIn("src/wm/menu.rs:1 uses execute_wm_colon_command in `pick`", res.stdout)

    def test_only_the_mod_line_makes_a_file_test_only(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = create_fixture(Path(tmp))
            wm = root / "src" / "wm"
            call = "fn y() { apply_restore_op(); }\n"
            (wm / "mod.rs").write_text(
                '#[cfg(test)]\n#[path = "a_tests.rs"]\nmod a;\n'
                "#[cfg(all(test, unix))]\nmod b;\nmod live_tests;\n",
                encoding="utf-8",
            )
            (wm / "a_tests.rs").write_text("mod inner;\n" + call, encoding="utf-8")
            (wm / "a_tests").mkdir()
            (wm / "a_tests" / "inner.rs").write_text(call, encoding="utf-8")
            (wm / "b.rs").write_text(call, encoding="utf-8")
            (wm / "live_tests.rs").write_text(call, encoding="utf-8")
            run_arch_check(root, "--update")
            res = run_arch_check(root, "--check")
            self.assertIn("src/wm/live_tests.rs:1 uses apply_restore_op", res.stdout)
            self.assertEqual(res.stdout.count("uses apply_restore_op"), 1, res.stdout)

    def test_a_test_only_field_or_arm_does_not_hide_the_code_after_it(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = create_fixture(Path(tmp))
            (root / "src" / "wm" / "mod.rs").write_text(
                "struct S {\n    a: u8,\n    #[cfg(test)]\n    pub(crate) probe: HashMap<u8, u8>,\n"
                "    b: u8,\n    #[cfg(test)]\n    last: u8\n}\n"
                "fn after() { script_studio_apply(); }\n"
                "fn m() { match 1 {\n    #[cfg(test)]\n    1 => {}\n    _ => { apply_dispatch_action(); }\n} }\n",
                encoding="utf-8",
            )
            run_arch_check(root, "--update")
            res = run_arch_check(root, "--check")
            self.assertIn("src/wm/mod.rs:9 uses script_studio_apply in `after`", res.stdout)
            self.assertIn("uses apply_dispatch_action in `m`", res.stdout)

    def test_every_executor_is_pinned(self) -> None:
        names = (
            "apply_restore_op", "director_apply", "execute_web_open_external", "script_studio_apply",
            "apply_dispatch_action", "run_pane_command", "handle_key_event",
        )
        with tempfile.TemporaryDirectory() as tmp:
            root = create_fixture(Path(tmp))
            body = "".join(f"    {n}();\n" for n in names)
            (root / "src" / "wm" / "menu.rs").write_text(f"fn pick() {{\n{body}}}\n", encoding="utf-8")
            run_arch_check(root, "--update")
            res = run_arch_check(root, "--check")
            for n in names:
                self.assertIn(f"uses {n} in `pick`", res.stdout)

    def test_pane_bytes_have_one_way_out(self) -> None:
        names = ("write_bytes", "push_input", "send_query_reply", "set_api_gate", "waive_echo_lock")
        with tempfile.TemporaryDirectory() as tmp:
            root = create_fixture(Path(tmp))
            body = "".join(f"    {n}();\n" for n in names)
            (root / "src" / "wm" / "menu.rs").write_text(f"fn pick() {{\n{body}}}\n", encoding="utf-8")
            run_arch_check(root, "--update")
            res = run_arch_check(root, "--check")
            for n in names:
                self.assertIn(f"uses {n} in `pick`", res.stdout)


if __name__ == "__main__":
    unittest.main()
