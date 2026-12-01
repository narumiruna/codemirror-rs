// Replay: node crates/parity-tests/tests/fixtures/yaml_flow_indent_alignment.mjs ARCHIVES
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets, projectInput} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'expected a directory of pinned npm archives');
const scratch = mkdtempSync(join(tmpdir(), 'cm-yaml-flow-indent.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {yaml} = await load('@codemirror/lang-yaml');
    const {EditorState} = await load('@codemirror/state');
    const {IndentContext, forceParsing, getIndentation, indentUnit} = await load('@codemirror/language');
    const open = doc => EditorState.create({doc, extensions: [yaml(), indentUnit.of('  ')]});

    function capture(state, source) {
        const {units, byteAt} = projectedOffsets(source);
        const view = {state, dispatch(spec) { this.state = this.state.update(spec).state; }};
        assert(forceParsing(view, units, 5000));
        state = view.state;
        const text = state.doc.toString();
        const probes = [];
        for (let at = 0; at <= units; at++) {
            const next = text.charCodeAt(at);
            if (next >= 0xDC00 && next <= 0xDFFF) continue;
            for (const mode of [0, 1, 2]) {
                const options = mode ? {simulateBreak: at, simulateDoubleBreak: mode === 2} : {};
                probes.push([byteAt(at), mode, getIndentation(new IndentContext(state, options), at)]);
            }
        }
        return probes;
    }

    for (const [name, source, edit] of [
        ['empty sequence', 'seq: [ ]\n', [']', '']],
        ['empty mapping', 'map: {   }\n', ['}', '']],
        ['nested empty mapping after a supplementary character', 'k: [😀, { },\r\n  {one: two}\r]\n'],
        ['explicit flow entry', 'k: [  ? a,\n  b  \n', ['a', 'a: value']],
        ['closer on another line', 'k: [\n]\n'],
        ['populated collection', 'k: [  first,\n  second\n]\n'],
    ]) {
        const state = open(source);
        const probes = capture(state, source);
        let next;
        if (edit) {
            const [remove, insert] = edit;
            const from = state.doc.toString().indexOf(remove);
            assert(from >= 0);
            const {byteAt} = projectedOffsets(source);
            const to = from + remove.length;
            const tr = state.update({changes: {from, to, insert}});
            const after = projectInput(source, tr);
            const probes = capture(tr.state, after);
            assert.deepEqual(probes, capture(open(after), after));
            next = {edit: [byteAt(from), byteAt(to), insert], after, probes};
        }
        console.log(JSON.stringify({name, source, probes, next}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
