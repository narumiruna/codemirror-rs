import hashlib
import tomllib
import unittest
from pathlib import Path

from package_crate import PUBLIC, merge_dependency, prepared_crate, read_manifest
from rust_module import module_source

ROOT = Path(__file__).resolve().parents[1]


class ModuleSourceTests(unittest.TestCase):
    def test_private_and_workspace_paths(self):
        source = (
            "use codemirror_state as state;\n"
            "use ::codemirror_search::Query;\n"
            "pub(in crate::tests) fn check<'a>(_: &'a str) -> crate :: Result {}\n"
        )
        expected = (
            "use crate::__bundled::codemirror_state as state;\n"
            "use crate::__bundled::codemirror_search::Query;\n"
            "pub(in crate::__bundled::codemirror_view::tests) fn check<'a>(_: &'a str)"
            " -> crate::__bundled::codemirror_view :: Result {}\n"
        )
        self.assertEqual(
            module_source(
                source, {"codemirror_state", "codemirror_search"}, "codemirror_view"
            ),
            expected,
        )

    def test_public_paths(self):
        source = "pub use codemirror_state::*;\nuse crate::EditorState;\n"
        expected = (
            "pub use crate::__bundled::codemirror_state::*;\nuse crate::EditorState;\n"
        )
        self.assertEqual(module_source(source, {"codemirror_state"}), expected)

    def test_comments_and_literals_are_not_paths(self):
        source = r"""//! Use codemirror_state::EditorState
/* crate::main /* nested crate::inner */ codemirror_state::EditorState */
let raw = r##"crate::main "
codemirror_state::EditorState"##;
let bytes = br#"codemirror_state::EditorState"#;
let string = "crate::main \" codemirror_state::EditorState";
let character = '\u{61}';
use crate::EditorState;
"""
        expected = source.replace(
            "use crate::EditorState;",
            "use crate::__bundled::codemirror_state::EditorState;",
        )
        self.assertEqual(
            module_source(source, {"codemirror_state"}, "codemirror_state"), expected
        )

    def test_component_manifest_dir(self):
        source = 'include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/example.jsonl"));'
        expected = (
            'include_str!(concat!(concat!(env!("CARGO_MANIFEST_DIR"), "/components/state"),'
            ' "/tests/fixtures/example.jsonl"));'
        )
        self.assertEqual(
            module_source(
                source, {"codemirror_state"}, "codemirror_state", "components/state"
            ),
            expected,
        )
        self.assertEqual(module_source(source, {"codemirror_state"}), source)


class StandaloneCrateTests(unittest.TestCase):
    def test_dependency_features_merge_without_weakening_other_constraints(self):
        plain = "1"
        raw = {"version": "1", "features": ["raw_value"]}
        std = {"version": "1", "features": ["std", "raw_value"]}
        self.assertEqual(merge_dependency(plain, raw, "dependencies", "serde_json"), raw)
        self.assertEqual(
            merge_dependency(std, raw, "dependencies", "serde_json"),
            {"version": "1", "features": ["raw_value", "std"]},
        )
        with self.assertRaisesRegex(ValueError, "Conflicting dependencies definitions"):
            merge_dependency(raw, "2", "dependencies", "serde_json")
        with self.assertRaisesRegex(ValueError, "Conflicting dependencies definitions"):
            merge_dependency(
                raw, raw | {"default-features": False}, "dependencies", "serde_json"
            )

    def test_package_metadata_and_notices(self):
        version = read_manifest(ROOT / PUBLIC)["package"]["version"]
        workspace_lock = tomllib.loads((ROOT / "Cargo.lock").read_text())["package"]
        with prepared_crate(ROOT) as crate:
            manifest = read_manifest(crate)
            self.assertEqual(manifest["package"]["version"], version)
            self.assertIn("raw_value", manifest["dependencies"]["serde_json"]["features"])
            package_lock = tomllib.loads((crate / "Cargo.lock").read_text())["package"]
            self.assertEqual(
                [p["name"] for p in package_lock if "source" not in p],
                ["codemirror-rs"],
            )
            self.assertEqual(
                [p for p in workspace_lock if "source" in p],
                [p for p in package_lock if "source" in p],
            )
            licenses = (crate / "LICENSE").read_text()
            project = (ROOT / "LICENSE").read_text()
            for path in (ROOT / "crates").glob("*/LICENSE"):
                self.assertIn(
                    path.read_text().removeprefix(project).lstrip("\n"), licenses
                )

    def test_package_inputs_are_reproducible(self):
        def snapshot(crate):
            return {
                path.relative_to(crate): hashlib.sha256(path.read_bytes()).digest()
                for path in crate.rglob("*")
                if path.is_file()
            }

        with prepared_crate(ROOT) as first, prepared_crate(ROOT) as second:
            self.assertEqual(snapshot(first), snapshot(second))


if __name__ == "__main__":
    unittest.main()
