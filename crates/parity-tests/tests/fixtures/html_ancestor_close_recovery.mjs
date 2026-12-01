// node crates/parity-tests/tests/fixtures/html_ancestor_close_recovery.mjs <pinned-archive-directory>
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'expected a directory of local npm archives');
const scratch = mkdtempSync(join(tmpdir(), 'html-ancestor-close-'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {html} = await load('@codemirror/lang-html');
    const {foldable, matchBrackets, syntaxTree} = await load('@codemirror/language');
    const {EditorState} = await load('@codemirror/state');
    const {IterMode} = await load('@lezer/common');
    assert(!existsSync(join(scratch, 'archives')), 'all archives must be local');

    function snapshot(state, source, probeNames) {
        const {byteAt} = projectedOffsets(source);
        const range = ({from, to}) => [byteAt(from), byteAt(to)];
        const rows = [];
        let depth = 0;
        syntaxTree(state).iterate({mode: IterMode.IgnoreMounts, enter(node) {
            rows.push([depth++, node.name, ...range(node)]);
        }, leave() { depth--; }});
        const folds = Array.from({length: state.doc.lines}, (_, index) => {
            const {from, to} = state.doc.line(index + 1);
            const fold = foldable(state, from, to);
            return fold ? range(fold) : null;
        });
        const hits = probeNames.map(name => {
            const from = state.doc.toString().indexOf(`<${name}>`);
            assert.notEqual(from, -1);
            const at = from + 2;
            const m = (pos, dir) => matchBrackets(state, pos, dir);
            const hit = m(at, -1) || m(at - 1, 1) || m(at, 1) || m(at + 1, -1);
            assert(hit);
            return [byteAt(at), range(hit.start), hit.end ? range(hit.end) : null, hit.matched];
        });
        return {rows, folds, hits};
    }

    for (const matchClosingTags of [true, false]) {
        for (const selfClosingTags of [false, true]) {
            const create = doc => EditorState.create({doc, extensions: html({matchClosingTags, selfClosingTags})});
            const cases = [
                ['punctuation before ancestor delimiter', '<a><b></a', '', ' x', '>', ['a', 'b']],
                ['missing delimiter at EOF', '<a><b></a', '>', '', '', ['a', 'b']],
                ['following siblings and real closing tags', '🦀\r\n<main>\r\n  <section>\r\n</MAIN\t', '', 'é😀', '>\r\n&copy;<em>x</em>\r\n</section>\r\n</main>', ['main', 'section', 'em']],
                ['trailing optional list item', '<main>\n<b>\n<li>item</main', '', ' / ', '>\ntail', ['main', 'b']],
                ['foreign ancestor', '<svg><a><b></a', '', '\t x', '></b></a></svg>', ['svg', 'a', 'b']],
                ['direct optional child control', '<ol>\n<li>item</ol', '', ' x', '>\ntail', ['ol', 'li']],
            ];
            if (!selfClosingTags) {
                cases.push(['ordinary slash-close control', '<a><b></a /', '>', ' >', 'tail', ['a', 'b']]);
            }
            for (const [name, left, removed, insert, right, probes] of cases) {
                const source = left + removed + right, broken = left + insert + right;
                const from = projectedOffsets(left).units;
                const initial = create(source);
                const changed = initial.update({changes: {from, to: from + removed.length, insert}}).state;
                const repaired = changed.update({changes: {from, to: from + insert.length, insert: removed}}).state;
                const before = snapshot(initial, source, probes), after = snapshot(changed, broken, probes);
                assert.deepEqual(after, snapshot(create(broken), broken, probes), name);
                assert.deepEqual(before, snapshot(repaired, source, probes), name);
                console.log(JSON.stringify({name, matchClosingTags, selfClosingTags, source,
                    at: Buffer.byteLength(left), removed, insert, before, after}));
            }
        }
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
