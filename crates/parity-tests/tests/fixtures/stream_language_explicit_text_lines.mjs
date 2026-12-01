// node crates/parity-tests/tests/fixtures/stream_language_explicit_text_lines.mjs <archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'pass the pinned archive root');
const scratch = mkdtempSync(join(tmpdir(), 'codemirror-stream-explicit-lines.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {EditorState, Text} = await load('@codemirror/state');
    const {StreamLanguage, getIndentation, syntaxTree} = await load('@codemirror/language');
    const language = StreamLanguage.define({
        mergeTokens: false,
        startState: () => ({n: 0}),
        blankLine(state) { state.n += 100; },
        token(stream, state) {
            const first = stream.sol();
            stream.match(/[\s\S]/u);
            state.n++;
            return first ? 'keyword' : state.n % 2 ? 'string' : 'number';
        },
        indent(state, after) { return 100 * state.n + Array.from(after).length; },
    });

    // Measure each line model in a fresh editor. Native edits may change the
    // stored line markers without changing bytes or disable raw CR projection.
    function snapshot(doc, edit, loneCrBreaks = true) {
        const raw = typeof doc === 'string';
        const extensions = [language.extension];
        let upstream, source;
        if (raw) {
            source = doc;
            upstream = loneCrBreaks ? doc : Text.of(doc.split(/\r?\n/));
        } else if (Array.isArray(doc)) {
            upstream = Text.of(doc);
            source = doc.join('\n');
        } else {
            upstream = doc.input;
            source = doc.input.split(doc.separator).join('\n');
            extensions.push(EditorState.lineSeparator.of(doc.separator));
        }
        const state = EditorState.create({doc: upstream, extensions});
        const offsets = new Map([[0, 0]]);
        let unit = 0, byte = 0;
        for (const piece of raw ? source.match(/\r\n|[\s\S]/gu) ?? [] : source) {
            unit += piece === '\r\n' ? 1 : piece.length;
            offsets.set(unit, byte += Buffer.byteLength(piece));
        }
        assert.equal(unit, state.doc.length);
        const tree = syntaxTree(state);
        assert.equal(tree.length, state.doc.length);
        const tokens = [];
        tree.iterate({enter({name, from, to}) {
            if (!['keyword', 'string', 'number'].includes(name)) return;
            assert(offsets.has(from) && offsets.has(to));
            tokens.push([name, offsets.get(from), offsets.get(to)]);
        }});
        const indentation = Array.from(offsets, ([pos, byte]) => [byte, getIndentation(state, pos)]);
        return {doc, source, edit, tokens, indentation};
    }

    function record(name, snapshots) {
        console.log(JSON.stringify({name, snapshots}));
    }

    record('custom separator with embedded LF, CRLF and CR', [
        snapshot({input: '::α\nβ\r::\t😀\r\nx\ry::::尾::', separator: '::'}),
    ]);
    const before = ['lead', 'β\r', '😀', '', 'tail'];
    const boundary = Buffer.byteLength('lead\nβ\r');
    record('replace a recorded LF with content and restore it without changing bytes', [
        snapshot(before),
        snapshot(['lead', 'β\r\n😀', '', 'tail'], [boundary, boundary + 1, ['\n']]),
        snapshot(before, [boundary, boundary + 1, ['', '']]),
    ]);
    const raw = 'α\rb\nend';
    const eof = Buffer.byteLength(raw);
    record('raw-to-structured append changes earlier CR from break to content', [
        snapshot(raw),
        snapshot(['α\rb', 'end\n😀'], [eof, eof, ['\n😀']]),
    ]);
    console.log(JSON.stringify({name: 'raw text with lone CR projection disabled', loneCrBreaks: false,
        snapshots: [snapshot('α\rβ\r\n😀', undefined, false)]}));
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
