"""Prepare a consumer of one extracted codemirror-rs archive, not a workspace path."""

import shutil
import sys
import tarfile
from pathlib import Path


def main():
    here, scratch, archive = map(Path, sys.argv[1:])
    repo = here.parents[4]
    crates = scratch / "crates"
    crates.mkdir()
    with tarfile.open(archive) as tar:
        tar.extractall(crates, filter="data")
    (package,) = crates.iterdir()
    package.rename(crates / "codemirror")
    native = crates / "lsp-client/native"
    shutil.copytree(
        repo / "crates/lsp-client/native",
        native,
        ignore=shutil.ignore_patterns("target"),
    )
    host = crates / "host"
    docs = scratch / "docs"
    docs.mkdir()
    shutil.copy(repo / "docs/codemirror-upstream.json", docs)
    src = host / "src"
    src.mkdir(parents=True)
    for f in ["layout.rs", "managed_probe.rs", "managed_docs.rs"]:
        shutil.copy(here.parent / f, src / f)
    for f in ["links.html", "main.rs", "commands.rs"]:
        shutil.copy(here / f, src / f)
    (host / "Cargo.toml").write_text("""[package]
name = "packaged-lsp-host"
version = "0.0.0"
edition = "2024"
publish = false
[workspace]
[dependencies]
codemirror-rs = {path = "../codemirror"}
codemirror-native-lsp-docs = {path = "../lsp-client/native"}
gpui = {package = "gpui-fast", version = "=0.1.13", default-features = false}
gpui-platform = {package = "gpui-fast-platform", version = "=0.1.13", default-features = false, features = ["x11"]}
serde_json = {version = "1", features = ["raw_value"]}
[profile.dev]
debug = 0
""")
    # Reuse the behavioral suites unchanged apart from public import paths. Copy
    # the fixtures from the archive; this also checks that packaging retained them.
    tests = host / "tests"
    tests.mkdir()
    source = repo / "crates/lsp-client/tests"
    shutil.copytree(
        crates / "codemirror/components/lsp-client/tests/fixtures", tests / "fixtures"
    )
    parity = crates / "parity-tests/tests/fixtures"
    parity.mkdir(parents=True)
    shutil.copy(
        repo / "crates/parity-tests/tests/fixtures/lsp_completion_trigger.jsonl", parity
    )
    paths = [
        source / "public_plugin.rs",
        source / "utf16_session.rs",
        *(source / "utf16_session").glob("*.rs"),
    ]
    paths_map = {
        "codemirror_lsp_client::": "codemirror_rs::lsp::",
        "codemirror_language::utf16::": "codemirror_rs::utf16::language::",
        **{
            f"codemirror_{name}::": "codemirror_rs::"
            for name in ["state", "view", "autocomplete", "lint"]
        },
    }
    for path in paths:
        code = path.read_text()
        for old, new in paths_map.items():
            code = code.replace(old, new)
        out = tests / path.relative_to(source)
        out.parent.mkdir(exist_ok=True)
        out.write_text(code)


if __name__ == "__main__":
    main()
