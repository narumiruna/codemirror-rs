"""Test native State APIs through an extracted codemirror-rs package.

Run at the workspace root: uv run python crates/state/tests/fixtures/native_package.py SCRATCH
Use a scratch directory outside the workspace. No files are published.
"""

import os
from pathlib import Path
import shutil
import subprocess
import sys
import tarfile
import tempfile
import tomllib


def main(scratch):
    root = Path(__file__).resolve().parents[4]
    scratch = Path(scratch).resolve()
    if scratch.is_relative_to(root):
        raise ValueError("scratch directory must be outside the source tree")
    scratch.mkdir(exist_ok=True, parents=True)
    sys.path.insert(0, str(root / "scripts"))
    from package_crate import prepared_crate

    tempfile.tempdir = str(scratch)
    target = scratch / "native-state-target"
    env = {**os.environ, "CARGO_TARGET_DIR": str(target)}

    def cargo(cwd, *args):
        subprocess.run(["cargo", *args, "--offline"], cwd=cwd, env=env, check=True)

    with tempfile.TemporaryDirectory(dir=scratch) as tmp:
        work = Path(tmp)
        with prepared_crate(root) as prepared:
            package = tomllib.loads((prepared / "Cargo.toml").read_text())["package"]
            name = f"{package['name']}-{package['version']}"
            cargo(prepared, "package", "--locked", "--no-verify", "--allow-dirty")
        with tarfile.open(target / "package" / f"{name}.crate") as archive:
            archive.extractall(work, filter="data")
        extracted = work / name
        consumer = work / "consumer"
        tests = consumer / "tests"
        tests.mkdir(parents=True)
        shutil.copyfile(extracted / "Cargo.lock", consumer / "Cargo.lock")
        (consumer / "Cargo.toml").write_text(
            '[package]\nname="native-state-consumer"\nversion="0.0.0"\nedition="2024"\n'
            f'[dependencies]\ncodemirror-rs={{path="../{name}"}}\nserde_json="1"\n'
        )
        shutil.copytree(
            extracted / "components/state/tests/fixtures", tests / "fixtures"
        )
        for test in [
            "native_config",
            "native_realm",
            "number_range_edit",
            "number_word",
        ]:
            source = (root / f"crates/state/tests/{test}.rs").read_text(
                encoding="utf-8"
            )
            (tests / f"{test}.rs").write_text(
                source.replace("use codemirror_state", "use codemirror_rs"),
                encoding="utf-8",
            )
        cargo(consumer, "test")


if __name__ == "__main__":
    main(sys.argv[1])
