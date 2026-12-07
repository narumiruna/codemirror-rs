"""Run Cargo on a standalone codemirror-rs package from the workspace sources."""

import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import tomllib
from contextlib import contextmanager
from pathlib import Path

from rust_module import BUNDLE, module_source

PUBLIC = Path("crates/codemirror")
PARITY = Path("crates/parity-tests")


def toml_value(value):
    if isinstance(value, dict):
        fields = ", ".join(
            f"{json.dumps(key)} = {toml_value(item)}" for key, item in value.items()
        )
        return "{ " + fields + " }"
    if isinstance(value, list):
        return "[" + ", ".join(map(toml_value, value)) + "]"
    return json.dumps(value, ensure_ascii=False)


def toml_section(name, values):
    return f"[{name}]\n" + "".join(
        f"{json.dumps(key)} = {toml_value(value)}\n"
        for key, value in sorted(values.items())
    )


def merge_dependency(first, second, section, name):
    if first == second:
        return first
    first = {"version": first} if isinstance(first, str) else first.copy()
    second = {"version": second} if isinstance(second, str) else second.copy()
    features = set(first.pop("features", [])) | set(second.pop("features", []))
    if first != second:
        raise ValueError(f"Conflicting {section} definitions for {name}")
    if features:
        first["features"] = sorted(features)
    return first


def bundled_manifest(public, workspace, components):
    manifests = [public, *components.values()]
    for manifest in manifests:
        name = manifest["package"]["name"]
        if set(manifest) - {"package", "dependencies", "dev-dependencies"}:
            raise ValueError(f"Unsupported manifest sections in {name}")
    metadata = {
        key: workspace["package"][key] if value == {"workspace": True} else value
        for key, value in public["package"].items()
    }
    sections = [toml_section("package", metadata)]
    for section in ("dependencies", "dev-dependencies"):
        dependencies = {}
        for manifest in manifests:
            for name, value in manifest.get(section, {}).items():
                if name in components:
                    if not isinstance(value, dict) or not (
                        value.get("workspace") is True or "path" in value
                    ):
                        raise ValueError(f"Expected a local dependency for {name}")
                    continue
                if (
                    isinstance(value, dict)
                    and {"path", "workspace", "git", "registry"} & value.keys()
                ):
                    raise ValueError(f"Cannot bundle non-registry dependency {name}")
                if name in dependencies:
                    value = merge_dependency(dependencies[name], value, section, name)
                dependencies[name] = value
        if dependencies:
            sections.append(toml_section(section, dependencies))
    return "\n".join(sections)


def bundled_lockfile(lock, public, private, test_package):
    blocks = re.split(r"(?m)(?=^\[\[package\]\]\n)", lock)
    packages = [tomllib.loads(block)["package"][0] for block in blocks[1:]]
    local = {public, *private, test_package}
    if sorted(p["name"] for p in packages if "source" not in p) != sorted(local):
        raise ValueError("Cargo.lock local packages must match the workspace")
    dependencies = sorted(
        {
            dep
            for package in packages
            if "source" not in package and package["name"] != test_package
            for dep in package.get("dependencies", [])
            if dep.split()[0] not in local
        }
    )
    replacement = (
        "dependencies = [\n"
        + "".join(f" {json.dumps(dep)},\n" for dep in dependencies)
        + "]"
    )
    output = [blocks[0]]
    for block, package in zip(blocks[1:], packages, strict=True):
        if package["name"] in private or package["name"] == test_package:
            continue
        if package["name"] == public:
            block, count = re.subn(
                r"(?ms)^dependencies = \[\n.*?^\]", lambda _: replacement, block
            )
            if count != 1:
                raise ValueError("Expected one public dependency list in Cargo.lock")
        output.append(block)
    return "".join(output)


def bundle_licenses(root, public, components):
    project = (root / "LICENSE").read_text(encoding="utf-8")
    license_text = (root / public / "LICENSE").read_text(encoding="utf-8")
    for path in components:
        text = (root / path / "LICENSE").read_text(encoding="utf-8")
        notices = text.removeprefix(project)
        if notices and notices not in license_text:
            license_text += "\n" + notices.lstrip("\n")
    return license_text


def copy_sources(source, target, module_names, component=None, manifest_dir=None):
    if any((source / path).exists() for path in ("build.rs", "src/bin", "src/main.rs")):
        raise ValueError(f"Expected a library-only package: {source}")
    shutil.copytree(source / "src", target / "src")
    exported_macros = set() if component else None
    sources = list((target / "src").rglob("*.rs"))
    support = Path("tests/support")
    if component and (source / support).is_dir():
        shutil.copytree(source / support, target / support)
        sources.extend((target / support).rglob("*.rs"))
    for path in sources:
        contents = path.read_text(encoding="utf-8")
        rewritten = module_source(
            contents, module_names, component, manifest_dir, exported_macros=exported_macros
        )
        if contents != rewritten:
            path.write_text(rewritten, encoding="utf-8")
    if exported_macros:
        # #[macro_export] puts bundled definitions at the package root. Restore
        # their component paths too, for other bundled modules' rewritten imports.
        library = target / "src/lib.rs"
        with library.open("a", encoding="utf-8") as output:
            for name in sorted(exported_macros):
                output.write(f"\npub use crate::{name};\n")
    fixtures = source / "tests/fixtures"
    if fixtures.is_dir():
        shutil.copytree(fixtures, target / "tests/fixtures")


def read_manifest(path):
    return tomllib.loads((path / "Cargo.toml").read_text(encoding="utf-8"))


@contextmanager
def prepared_crate(root):
    workspace = read_manifest(root)["workspace"]
    public = read_manifest(root / PUBLIC)
    parity = read_manifest(root / PARITY)["package"]
    paths = [
        path for path in map(Path, workspace["members"]) if path not in {PUBLIC, PARITY}
    ]
    components = {}
    modules = {}
    for path in paths:
        manifest = read_manifest(root / path)
        name = manifest["package"]["name"]
        if manifest["package"].get("publish") is not False or name in components:
            raise ValueError(f"Expected a unique private workspace crate: {name}")
        components[name] = manifest
        modules[name.replace("-", "_")] = path
    with tempfile.TemporaryDirectory(prefix="codemirror-package-") as directory:
        crate = Path(directory) / "codemirror"
        copy_sources(root / PUBLIC, crate, modules)
        shutil.copytree(root / PUBLIC / "tests", crate / "tests", dirs_exist_ok=True)
        shutil.copyfile(root / PUBLIC / "README.md", crate / "README.md")
        (crate / "LICENSE").write_text(
            bundle_licenses(root, PUBLIC, paths), encoding="utf-8"
        )
        (crate / "Cargo.toml").write_text(
            bundled_manifest(public, workspace, components), encoding="utf-8"
        )
        lock = (root / "Cargo.lock").read_text(encoding="utf-8")
        (crate / "Cargo.lock").write_text(
            bundled_lockfile(
                lock, public["package"]["name"], components, parity["name"]
            ),
            encoding="utf-8",
        )

        entries = []
        for name, path in sorted(modules.items()):
            component = crate / "components" / path.name
            copy_sources(
                root / path, component, modules, name, f"components/{path.name}"
            )
            if path == Path("vendor/perex"):
                shutil.copyfile(root / path / "PROVENANCE.md", component / "PROVENANCE.md")
                shutil.copytree(root / path / "third_party", component / "third_party")
            entries.append(
                f'#[path = "{path.name}/src/lib.rs"]\npub(crate) mod {name};\n'
            )
        # The languages unit tests include this parity fixture by relative path.
        fixture = Path("parity-tests/tests/fixtures/deep_glr.jsonl")
        destination = crate / "components" / fixture
        destination.parent.mkdir(parents=True)
        shutil.copyfile(root / "crates" / fixture, destination)
        (crate / "components/mod.rs").write_text("".join(entries), encoding="utf-8")
        with (crate / "src/lib.rs").open("a", encoding="utf-8") as entry:
            # Private modules retain exports used only by workspace consumers.
            entry.write(
                f"\n#[allow(dead_code, unused_imports)]\n"
                f'#[path = "../components/mod.rs"]\nmod {BUNDLE};\n'
            )
        yield crate


def run_cargo(root, arguments):
    root = root.resolve()
    environment = os.environ.copy()
    target = Path(environment.get("CARGO_TARGET_DIR", "target"))
    environment["CARGO_TARGET_DIR"] = str(root / target)
    with prepared_crate(root) as crate:
        subprocess.run(["cargo", *arguments], cwd=crate, env=environment, check=True)


if __name__ == "__main__":
    run_cargo(Path.cwd(), sys.argv[1:])
