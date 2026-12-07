// Replay with Node, the pinned npm archive directory, and optional --emit.
import assert from 'node:assert/strict';
import {mkdtempSync, readFileSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const scratch = mkdtempSync(join(tmpdir(), 'css-stored-string.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {css, cssCompletionSource} = await load('@codemirror/lang-css');
    const {EditorState, Text} = await load('@codemirror/state');
    const {ensureSyntaxTree} = await load('@codemirror/language');
    const {CompletionContext} = await load('@codemirror/autocomplete');
    globalThis.document = {body: {style: {width: '', color: ''}}};
    const support = css(), rows = [];
    const unicode = ['.猫 { --tone: red; content: "😀go\\\r', 'next"; color: var(--to); }'];
    for (const [name, lines, separator, raw, probe] of [
        ['double quote with default policy', unicode, null, false, 'var(--to'],
        ['single quote with explicit policy', [".a { content: 'one\\\r", "two'; width: 2px; }"], '||', false, '; wi'],
        ['empty string with a broken escape', ['a { content: "\\\r', '"; width: 2px; }'], null, false, '; wi'],
        ['escaped selector keeps its content CR', ['.舟\\\r', '{ content: "one\\\r', 'two"; width: 2px; }'],
            null, false, '; wi'],
        ['two stored strings with a missing call closer', ['a { content: "one\\\r', 'two"; }',
            "b { content: '猫\\\r", "two'; width: fn(1px; color: red; }"], '||', false, '; wi'],
        ['same bytes with a raw CRLF break', unicode, null, true, 'var(--to'],
    ]) {
        const source = lines.join('\n');
        const state = EditorState.create({doc: raw ? source : Text.of(lines), extensions: [
            support, separator == null ? [] : EditorState.lineSeparator.of(separator),
        ]});
        const snapshots = [], edits = [];
        const snapshot = (state, source) => {
            // Match the native byte offsets. The raw control has only one unit at CRLF.
            assert.equal(state.doc.toString(), raw ? source.replace('\r\n', '\n') : source);
            const offsets = new Map([[0, 0]]);
            let pos = 0, byte = 0;
            for (const part of source.match(raw ? /\r\n|[^]/gu : /[^]/gu)) {
                pos += part === '\r\n' ? 1 : part.length;
                byte += Buffer.byteLength(part);
                offsets.set(pos, byte);
            }
            assert.equal(pos, state.doc.length);
            const at = pos => {
                assert(offsets.has(pos), `${name}: no byte offset for ${pos}`);
                return offsets.get(pos);
            };
            const tree = ensureSyntaxTree(state, state.doc.length, 5000);
            assert(tree);
            const nodes = [];
            let depth = 0;
            tree.iterate({enter(n) { nodes.push([n.name, at(n.from), at(n.to), depth++]); },
                leave() { depth--; }});
            const index = state.doc.toString().lastIndexOf(probe);
            assert(index >= 0);
            const head = index + probe.length;
            const completion = [false, true].map(explicit => {
                const result = cssCompletionSource(new CompletionContext(state, head, explicit));
                return result ? [at(result.from), result.to == null ? null : at(result.to),
                    result.options.map(({label, type}) => [label, type])] : null;
            });
            snapshots.push({nodes, head: at(head), completion});
        };
        snapshot(state, source);
        if (!raw) {
            const cr = source.lastIndexOf('\r'), byte = Buffer.byteLength(source.slice(0, cr));
            assert.equal(source[cr + 1], '\n');
            const repaired = state.update({changes: {from: cr, to: cr + 1}}).state;
            edits.push([byte, byte + 1, '']);
            snapshot(repaired, source.slice(0, cr) + source.slice(cr + 1));
            const restored = repaired.update({changes: {from: cr, insert: Text.of(['\r'])}}).state;
            edits.push([byte, byte, '\r']);
            snapshot(restored, source);
            assert.deepEqual(snapshots[0], snapshots[2]);
        }
        rows.push(JSON.stringify({name, lines, separator, raw, edits, snapshots}));
    }
    const actual = rows.join('\n') + '\n';
    if (process.argv.includes('--emit')) process.stdout.write(actual);
    else assert.equal(actual, readFileSync(new URL('./stored_string.jsonl', import.meta.url), 'utf8'));
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
