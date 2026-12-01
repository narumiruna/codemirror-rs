// node stream_language_line_endings.mjs <archive-root> > stream_language_line_endings.jsonl
import assert from 'node:assert/strict';
import {mkdtempSync, realpathSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'pass the pinned archive root');
const scratch = mkdtempSync(join(realpathSync(tmpdir()), 'codemirror-stream-lines.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {EditorState} = await load('@codemirror/state');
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

    function snapshot(source, edit) {
        // Measure each raw snapshot in a fresh editor. An edit between the bytes
        // of CRLF has no equivalent position in the normalized document.
        const state = EditorState.create({doc: source, extensions: language.extension});
        const offsets = new Map([[0, 0]]);
        let unit = 0, byte = 0;
        for (const piece of source.match(/\r\n|[\s\S]/gu) ?? []) {
            unit += piece === '\r\n' ? 1 : piece.length;
            offsets.set(unit, byte += Buffer.byteLength(piece));
        }
        assert.equal(unit, state.doc.length);
        const tokens = [];
        const tree = syntaxTree(state);
        assert.equal(tree.length, state.doc.length);
        tree.iterate({enter({name, from, to}) {
            if (!['keyword', 'string', 'number'].includes(name)) return;
            assert(offsets.has(from) && offsets.has(to));
            tokens.push([name, offsets.get(from), offsets.get(to)]);
        }});
        const indentation = Array.from(offsets.keys(), pos => getIndentation(state, pos));
        return {source, edit, tokens, indentation};
    }

    function replay(name, source, edits = []) {
        const snapshots = [snapshot(source)];
        for (const edit of edits) {
            const [from, to, insert] = edit;
            const raw = Buffer.from(source);
            source = Buffer.concat([raw.subarray(0, from), Buffer.from(insert), raw.subarray(to)]).toString();
            snapshots.push(snapshot(source, edit));
        }
        console.log(JSON.stringify({name, snapshots}));
    }

    const breaks = ['\n', '\r\n', '\r'];
    for (const [name, parts] of [
        ['content', ['α{', '', '\t😀x', ' )']],
        ['empty edges', ['', '猫', '', '']],
        ['whitespace', ['\uFEFFx', ' β', '\t猫', '  ']],
    ]) {
        for (const [a, first] of breaks.entries()) {
            for (const [b, second] of breaks.entries()) {
                for (const [c, third] of breaks.entries()) {
                    replay(`${name} ${a}${b}${c}`, parts[0] + first + parts[1] + second + parts[2] + third + parts[3]);
                }
            }
        }
    }
    replay('empty', '');
    replay('append LF after terminal CR and undo', '😀\r', [[5, 5, '\n'], [5, 6, ''], [5, 5, '猫']]);
    replay('join CR and LF by replacing the line content', '猫\rx\n😀', [[4, 5, ''], [4, 4, 'α'], [3, 4, '\r\n']]);
    replay('split CRLF by inserting between its bytes', 'é\r\n猫', [[3, 3, '😀'], [3, 7, ''], [2, 3, '\n']]);
    replay('introduce and then remove a lone CR', 'first\n\t😀\r\nlast', [[6, 6, '\r'], [6, 7, ''], [5, 6, '\r']]);
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
