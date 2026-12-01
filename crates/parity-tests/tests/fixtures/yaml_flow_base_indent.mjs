// Replay with Node.js and the local SHA-512-pinned npm archives.
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets, projectInput} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'expected a directory of pinned npm archives');
const scratch = mkdtempSync(join(tmpdir(), 'cm-yaml-flow-base-indent.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {yaml} = await load('@codemirror/lang-yaml');
    const {EditorState} = await load('@codemirror/state');
    const {IndentContext, forceParsing, getIndentation, indentUnit} = await load('@codemirror/language');
    const open = doc => EditorState.create({doc, extensions: [yaml(), indentUnit.of('  ')]});

    function capture(state, source, innerOpen) {
        const {units, byteAt} = projectedOffsets(source);
        const view = {state, dispatch(spec) { this.state = this.state.update(spec).state; }};
        assert(forceParsing(view, units, 5000));
        const probes = [];
        for (let line = 1; line <= state.doc.lines; line++) {
            const {from} = state.doc.line(line);
            probes.push([byteAt(from), false, getIndentation(view.state, from)]);
        }
        const at = state.doc.toString().lastIndexOf(innerOpen) + 1;
        assert(at > 0);
        const context = new IndentContext(view.state, {simulateBreak: at});
        probes.push([byteAt(at), true, getIndentation(context, at)]);
        return probes;
    }

    for (const [name, source, innerOpen, removed] of [
        ['quoted key and nested sequence', '{"long\n  key": [\n    elem\n  ]}\n', '[', ']}'],
        ['implicit mapping in a sequence, with CRLF and UTF-8', 'top: ["名😀\r\n    key": {\r\n      nested: true\r\n    }]\r\n', '{', '}]'],
        ['plain key and nested mapping', '{long\n    key: {\n      item: true\n    }}\n', '{'],
        ['skip a preceding sibling that covers the line start', 'top: ["long\n    value", [\n  item\n]]\n', '['],
        ['skip a preceding collection that covers the line start', 'top: [[\n    1], [\n  2\n]]\n', '['],
    ]) {
        const state = open(source);
        const probes = capture(state, source, innerOpen);
        let next;
        if (removed) {
            const from = state.doc.toString().lastIndexOf(removed);
            assert(from >= 0);
            const to = from + removed.length;
            const {byteAt} = projectedOffsets(source);
            const tr = state.update({changes: {from, to}});
            const after = projectInput(source, tr);
            const probes = capture(tr.state, after, innerOpen);
            assert.deepEqual(probes, capture(open(after), after, innerOpen));
            next = {edit: [byteAt(from), byteAt(to)], after, probes};
        }
        console.log(JSON.stringify({name, source, probes, next}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
