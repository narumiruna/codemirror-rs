// node crates/parity-tests/tests/fixtures/yaml_recovered_flow_closer_indent.mjs ARCHIVES
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets, projectInput} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

const scratch = mkdtempSync(join(tmpdir(), 'cm-yaml-flow-closer.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {yamlLanguage, yamlFrontmatter} = await load('@codemirror/lang-yaml');
    const {EditorState} = await load('@codemirror/state');
    const {forceParsing, getIndentation, IndentContext, indentNodeProp, syntaxTree} = await load('@codemirror/language');
    // Change an unrelated rule so the native editor uses the configured node rows.
    const configured = yamlLanguage.configure({props: [indentNodeProp.add({BlockLiteral: () => 13})]});
    const modes = [
        [false, '', configured],
        [true, '---\r\nfront: 前😀\r\n---\r\n', yamlFrontmatter({content: configured})],
    ];

    for (const [wrapped, prefix, language] of modes) {
        for (const [name, body, closer] of [
            ['sequence', 'root: [\r\n  "😀\r    ] text",\r\n  tail\r\n', ']'],
            ['aligned mapping', 'root: { key: "😀\r    } text",\r\n  other: tail\r\n', '}'],
        ]) {
            let source = prefix + body;
            const create = doc => EditorState.create({doc, extensions: language});
            let state = create(source);
            const snapshot = () => {
                const {units, byteAt} = projectedOffsets(source);
                const view = {state, dispatch(spec) { this.state = this.state.update(spec).state; }};
                assert(forceParsing(view, units, 5000));
                state = view.state;
                const doc = state.doc.toString();
                const marker = doc.indexOf(' text"');
                assert(marker >= 0);
                const positions = [state.doc.lineAt(marker).from, marker - 1];
                if (doc.endsWith(closer)) positions.push(state.doc.lineAt(units).from);
                const probes = positions.flatMap(at => [0, 1, 2].map(mode => {
                    const options = mode ? {simulateBreak: at, simulateDoubleBreak: mode === 2} : {};
                    return [byteAt(at), mode, getIndentation(new IndentContext(state, options), at)];
                }));
                return {source, probes};
            };
            const edit = (from, to, insert) => {
                const {byteAt} = projectedOffsets(source);
                const change = [byteAt(from), byteAt(to), insert];
                const tr = state.update({changes: {from, to, insert}});
                source = projectInput(source, tr);
                state = tr.state;
                const actual = snapshot();
                const incremental = state;
                state = create(source);
                assert.deepEqual(snapshot(), actual, name);
                state = incremental;
                return {change, ...actual};
            };
            const before = snapshot();
            assert(syntaxTree(state).toString().includes('⚠'), name);
            const repaired = edit(state.doc.length, state.doc.length, '   ' + closer);
            assert(!syntaxTree(state).toString().includes('⚠'), name);
            const at = state.doc.toString().indexOf(closer + ' text"');
            assert(at >= 0);
            const control = edit(at, at + 1, 'x');
            console.log(JSON.stringify({name, wrapped, before, edits: [repaired, control]}));
        }
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
