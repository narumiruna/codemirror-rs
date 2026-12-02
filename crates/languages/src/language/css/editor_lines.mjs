// Replay with Node, the pinned npm archive directory, and optional --emit.
import assert from 'node:assert/strict';
import {mkdtempSync, readFileSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const scratch = mkdtempSync(join(tmpdir(), 'css-stored-lines.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {css} = await load('@codemirror/lang-css');
    const {EditorState, Text} = await load('@codemirror/state');
    const {bracketMatching, ensureSyntaxTree, getIndentation, matchBrackets} = await load('@codemirror/language');
    const {ViewPlugin} = await load('@codemirror/view');
    const support = css();
    const rows = [];
    for (const [name, lines, options, modes] of [
        ['forward cutoff with both kinds of content CR', ['/*(😀\r', ')\r*/'],
            {maxScanDistance: 4}, ['stored', 'explicit', 'raw']],
        ['forward cutoff with only a trailing CR', ['/*(😀\r', ')*/'],
            {maxScanDistance: 4}, ['stored', 'explicit', 'raw']],
        ['same-line scan may exceed the cap', ['/*(😀\r)*/'], {maxScanDistance: 1}, ['stored', 'raw']],
        ['forward exact cap', ['/*(😀\r', ')*/'], {maxScanDistance: 5}, ['stored']],
        ['backward cutoff', ['/*(', '舟\r', '😀)*/'], {maxScanDistance: 6}, ['stored', 'raw']],
        ['backward exact cap', ['/*(', '舟\r', '😀)*/'], {maxScanDistance: 7}, ['stored']],
        ['marked delimiters ignore the cap', ['.舟[title\r', '] {', '  color: f(😀\r', ');', '}'],
            {brackets: '«»', maxScanDistance: 1, afterCursor: false}, ['stored', 'raw']],
        ['lone CR in an aligned line', ['.a {\r     margin: calc(1px +', '  2px);', '}'],
            {}, ['stored', 'explicit', 'raw']],
        ['escaped content CR belongs to the selector name', ['.舟\\\r', '{', '  color: red;', '}'],
            {}, ['stored', 'explicit']],
    ]) for (const mode of modes) {
        const source = lines.join('\n');
        const raw = mode === 'raw';
        let hit;
        const matching = bracketMatching({...options, renderMatch(value) { hit = value; return []; }});
        const plugin = matching.flat(Infinity).find(extension => extension instanceof ViewPlugin);
        assert(plugin);
        const state = EditorState.create({
            doc: raw ? source : Text.of(lines),
            extensions: [support, matching, mode === 'explicit' ? EditorState.lineSeparator.of('||') : []],
        });
        const offsets = [[0, 0]];
        let byte = 0, pos = 0;
        for (const part of source.match(raw ? /\r\n|[^]/gu : /[^]/gu)) {
            byte += Buffer.byteLength(part);
            pos += part === '\r\n' ? 1 : part.length;
            offsets.push([pos, byte]);
        }
        assert.equal(pos, state.doc.length);
        const byteAt = new Map(offsets);
        const toByte = at => {
            assert(byteAt.has(at), `${name}: no byte offset for ${at}`);
            return byteAt.get(at);
        };
        const tree = ensureSyntaxTree(state, pos, 5000);
        assert(tree);
        const nodes = [];
        let depth = 0;
        tree.iterate({enter(n) { nodes.push([n.name, toByte(n.from), toByte(n.to), depth++]); },
            leave() { depth--; }});
        assert(!nodes.some(([kind]) => kind === '⚠'), name);
        const span = ({from, to}) => [toByte(from), toByte(to)];
        const result = value => value ? [span(value.start), value.end ? span(value.end) : null, value.matched] : null;
        const checks = offsets.map(([anchor, at]) => {
            const selected = state.update({selection: {anchor}}).state;
            hit = null;
            plugin.create({state: selected});
            const backward = matchBrackets(state, anchor, -1, options);
            const forward = matchBrackets(state, anchor, 1, options);
            assert.deepEqual(hit, backward || (anchor > 0 && matchBrackets(state, anchor - 1, 1, options)) ||
                (options.afterCursor !== false && (forward ||
                    (anchor < state.doc.length && matchBrackets(state, anchor + 1, -1, options)))) || null);
            return [at, result(hit), result(backward), result(forward)];
        });
        const geometry = Array.from({length: state.doc.lines}, (_, i) => {
            const line = state.doc.line(i + 1);
            return [...span(line), line.text, getIndentation(state, line.from)];
        });
        rows.push(JSON.stringify({name, mode, lines, options, nodes, geometry, checks}));
    }
    const actual = rows.join('\n') + '\n';
    if (process.argv.includes('--emit')) process.stdout.write(actual);
    else assert.equal(actual, readFileSync(new URL('./editor_lines.jsonl', import.meta.url), 'utf8'));
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
