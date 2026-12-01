// Replay the Markdown and default keymaps at a quoted JSON fence prefix.
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';
import {projectedOffsets} from './editor_line_offsets.mjs';

const scratch = mkdtempSync(join(tmpdir(), 'cm-markdown-json-prefix-keys.'));
try {
    const {load} = pinnedModules(process.argv[2], scratch);
    const {EditorState, Text} = await load('@codemirror/state');
    const {keymap, runScopeHandlers} = await load('@codemirror/view');
    const {defaultKeymap} = await load('@codemirror/commands');
    const {markdown} = await load('@codemirror/lang-markdown');
    const {jsonLanguage} = await load('@codemirror/lang-json');
    const quoted = ['> ```json', '> [', '>  1,', '>  2', '> ]', '> ```'];
    const prefix = ['opening fence prefix', 0, 2];
    const body = ['body quote prefix', 2, 2];
    for (const [name, fence, stored, addKeymap, locations] of [
        ['stored quoted JSON', quoted, true, true, [prefix, body]],
        ['raw quoted JSON', quoted, false, true, [prefix, body]],
        ['stored with Markdown keymap disabled', quoted, true, false, [prefix]],
        ['contiguous JSON', quoted.map(line => line.slice(2)), false, true, [['before JSON item', 2, 1]]],
    ]) {
        // Raw input normalizes this CRLF. With Text.of, the CR is line content.
        const lines = ['Hi 💡\r', '', ...fence];
        const source = lines.join('\n');
        const byteAt = (text, pos) => stored
            ? Buffer.byteLength(text.slice(0, pos)) : projectedOffsets(text).byteAt(pos);
        const doc = stored ? Text.of(lines) : source;
        const initial = EditorState.create({doc, extensions: [
            keymap.of(defaultKeymap),
            markdown({codeLanguages: name => name === 'json' ? jsonLanguage : null, addKeymap}),
        ]});
        const regions = jsonLanguage.findRegions(initial)
            .map(({from, to}) => [byteAt(source, from), byteAt(source, to)]);
        assert.equal(regions.length, fence === quoted ? 4 : 1);
        const probes = [];
        for (const [location, line, col] of locations) for (const key of ['Enter', 'Backspace']) {
            const pos = initial.doc.line(line + 3).from + col;
            const state = initial.update({selection: {anchor: pos}}).state;
            let tr;
            const view = {state, dispatch(transaction) { tr = transaction; }};
            assert(runScopeHandlers(view, {key}, 'editor'));
            const edits = [];
            tr.changes.iterChanges((from, to, _fromB, _toB, insert) => {
                edits.unshift([byteAt(source, from), byteAt(source, to), insert.toString()]);
            });
            let bytes = Buffer.from(source);
            for (const [from, to, insert] of edits) {
                bytes = Buffer.concat([bytes.subarray(0, from), Buffer.from(insert), bytes.subarray(to)]);
            }
            const output = bytes.toString();
            assert.equal(stored ? output : output.replaceAll('\r\n', '\n'), tr.newDoc.toString());
            probes.push({location, key, at: byteAt(source, pos), output, head: byteAt(output, tr.newSelection.main.head)});
        }
        console.log(JSON.stringify({name, source, storedLines: stored ? lines : undefined, addKeymap, regions, probes}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
