// Capture pinned YAML body trees with default and explicit LF separators.
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {projectedOffsets} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

const scratch = mkdtempSync(join(tmpdir(), 'yaml-body-lines.'));
try {
    const {load} = pinnedModules(process.argv[2], scratch);
    const {yamlLanguage, yamlFrontmatter} = await load('@codemirror/lang-yaml');
    const {EditorState} = await load('@codemirror/state');
    const {ensureSyntaxTree} = await load('@codemirror/language');
    const {IterMode, NodeProp} = await load('@lezer/common');
    const header = '---\nname: 猫\n---\n';
    function record(state, source, separator) {
        const {units, byteAt} = separator === null ? projectedOffsets(source) : {
            units: source.length, byteAt: at => Buffer.byteLength(source.slice(0, at)),
        };
        const wrapper = ensureSyntaxTree(state, units, 10000);
        assert(wrapper && wrapper.length === units);
        let mount;
        wrapper.iterate({mode: IterMode.IgnoreMounts, enter(node) {
            if (node.name === 'Body' && node.from === header.length) mount = node.tree?.prop(NodeProp.mounted);
        }});
        assert(mount && mount.tree.type.name === 'Stream');
        const rows = [];
        let depth = 0;
        mount.tree.iterate({enter(node) {
            assert(!node.type.isError);
            rows.push([depth++, node.name, byteAt(header.length + node.from), byteAt(header.length + node.to)]);
        }, leave() { depth--; }});
        return rows;
    }
    for (const [name, body, old] of [
        ['comment and mapping', '# 😀\rhidden: 1\nroot:\n  visible: yes\n', 'hidden'],
        ['flow sequence', 'root: [\r  "😀",\n  old\n]\n', 'old'],
        ['block literal', 'body: |\r  first 😀\n  old\nnext: true\n', 'old'],
        ['quoted value', 'list:\n  - "é\r  old 😀"\n  - final\r', 'old'],
    ]) {
        const source = header + body, insert = '舟😀';
        const from = source.indexOf(old), to = from + old.length;
        const result = source.slice(0, from) + insert + source.slice(to);
        const edit = [Buffer.byteLength(source.slice(0, from)), Buffer.byteLength(source.slice(0, to)), insert];
        for (const separator of [null, '\n']) {
            let baseline;
            for (const strict of [false, true]) {
                const extensions = [yamlFrontmatter({content: yamlLanguage.configure({strict})})];
                if (separator !== null) extensions.push(EditorState.lineSeparator.of(separator));
                const open = doc => EditorState.create({doc, extensions});
                const before = open(source);
                const after = before.update({changes: {from, to, insert}}).state;
                const records = [record(before, source, separator), record(after, result, separator)];
                assert.deepEqual(records[1], record(open(result), result, separator));
                if (strict) assert.deepEqual(baseline, records);
                else baseline = records;
            }
            console.log(JSON.stringify({name, source, separator, edit, result, records: baseline}));
        }
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
