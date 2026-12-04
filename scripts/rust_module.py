"""Rewrite Rust crate paths in the generated package, not in the workspace."""

import re

BUNDLE = "__bundled"
BLOCK_DELIMITER = re.compile(r"/\*|\*/")


def block_end(source, start):
    depth = 1
    for delimiter in BLOCK_DELIMITER.finditer(source, start):
        depth += 1 if delimiter[0] == "/*" else -1
        if depth == 0:
            return delimiter.end()
    raise ValueError("Unterminated Rust block comment")


def module_source(
    source, module_names, component=None, manifest_dir=None, *, exported_macros=None
):
    names = "|".join(re.escape(name) for name in sorted(module_names))
    tokens = re.compile(
        "|".join(
            (
                r'(?<!\w)[bc]?r(?P<hashes>[#]*)".*?"(?P=hashes)',
                r"//[^\n]*",
                r"(?P<block>/\*)",
                r'"(?:[^"\\]|\\.)*"',
                r"'(?:[^'\\\n]|\\(?:u\{[^}]+\}|x[0-9a-fA-F]{2}|.))'",
                r'(?P<manifest>env!\("CARGO_MANIFEST_DIR"\))',
                r"#\[\s*macro_export\s*\]\s*macro_rules!\s*(?P<macro_name>\w+)",
                r"(?P<crate_visibility>\bpub\s*\(\s*(?:in\s+)?crate\s*\))",
                rf"(?P<import>\buse\s+)(?P<alias>{names})(?=\s*(?:as\b|;))",
                # A macro's $crate paths must refer to the public crate surface.
                rf"(?<![\w:$])(?P<root>(?:::)?(?:crate|{names}))(?=\s*::)",
            )
        ),
        re.DOTALL,
    )
    parts = []
    start = 0
    while match := tokens.search(source, start):
        parts.append(source[start : match.start()])
        start = match.end()
        if match["block"]:
            start = block_end(source, start)
            parts.append(source[match.start() : start])
        elif match["manifest"] and manifest_dir:
            parts.append(f'concat!({match[0]}, "/{manifest_dir}")')
        elif match["macro_name"] and exported_macros is not None:
            exported_macros.add(match["macro_name"])
            parts.append(match[0])
        elif match["crate_visibility"] and component:
            parts.append(f"pub(in crate::{BUNDLE}::{component})")
        elif match["alias"]:
            parts.append(f"{match['import']}crate::{BUNDLE}::{match['alias']}")
        elif match["root"]:
            name = match["root"].removeprefix("::")
            name = component if name == "crate" else name
            parts.append(f"crate::{BUNDLE}::{name}" if name else match[0])
        else:
            parts.append(match[0])
    parts.append(source[start:])
    return "".join(parts)
