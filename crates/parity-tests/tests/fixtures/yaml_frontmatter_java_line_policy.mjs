// Capture pinned Java body nodes after YAML front matter with a lone CR.
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {projectedOffsets} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

const scratch = mkdtempSync(join(tmpdir(), 'yaml-java-line-policy.'));
try {
    const {load} = pinnedModules(process.argv[2], scratch);
    const {yamlFrontmatter} = await load('@codemirror/lang-yaml');
    const {javaLanguage} = await load('@codemirror/lang-java');
    const {EditorState} = await load('@codemirror/state');
    const {ensureSyntaxTree} = await load('@codemirror/language');
    const {IterMode, NodeProp} = await load('@lezer/common');
    const head = '---\nname: 猫\n---\n';
    for (const [top, strict, body] of [
        ['Program', false, '// 💡\rclass Hidden {}\nclass Kept {}\n'],
        ['Program', true, '// 💡\rclass Hidden {}\nclass Kept {}\n'],
        ['ClassContent', true, 'int seed;\n// 💡\rint Hidden;\nvoid run() {}\n'],
    ]) {
        for (const separator of [null, '\n']) {
            const source = head + body;
            const {units, byteAt} = separator === null ? projectedOffsets(source) : {
                units: source.length, byteAt: at => Buffer.byteLength(source.slice(0, at)),
            };
            const extensions = [yamlFrontmatter({content: javaLanguage.configure({top, strict})})];
            if (separator !== null) extensions.push(EditorState.lineSeparator.of(separator));
            const state = EditorState.create({doc: source, extensions});
            const tree = ensureSyntaxTree(state, units, 10000);
            assert(tree && tree.length === units);
            let mounted;
            tree.iterate({mode: IterMode.IgnoreMounts, enter(node) {
                if (node.name === 'Body' && node.from === head.length) mounted = node.tree?.prop(NodeProp.mounted);
            }});
            assert(mounted && mounted.tree.type.name === top);
            const nodes = [];
            let depth = 0;
            mounted.tree.iterate({enter(node) {
                nodes.push([depth++, node.name, byteAt(head.length + node.from), byteAt(head.length + node.to)]);
            }, leave() { depth--; }});
            assert(nodes.every(([, n]) => n !== '⚠'));
            console.log(JSON.stringify({top, strict, source, separator, nodes}));
        }
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
