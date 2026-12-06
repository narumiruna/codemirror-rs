// From the repository root, using the manifest's pinned npm archives:
// node crates/view/tests/fixtures/utf16_composition.mjs <archive-root> > crates/view/tests/fixtures/utf16_composition.tsv
import assert from 'node:assert/strict';
import {appendFileSync, mkdtempSync, readFileSync, rmSync, writeFileSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const root = mkdtempSync(join(tmpdir(), 'utf16-composition-'));
try {
    const {install, load} = pinnedModules(resolve(process.argv[2]), root, {offline: true});
    const {EditorSelection: S, EditorState, RangeSet, RangeValue, Text, Transaction} = await load('@codemirror/state');
    const {url} = install('@codemirror/view');
    const source = readFileSync(url, 'utf8');
    const seam = 'function findCompositionNode(view, headPos) {';
    assert.equal(source.split(seam).length, 2);
    // Expose the pinned observer and default planner. Substitute only the DOM
    // lookup. The scripted node here uses post-primary-edit coordinates.
    writeFileSync(url, source.replace(seam, `${seam}\n    if ('fixtureCompositionNode' in view) return view.fixtureCompositionNode;`));
    appendFileSync(url, '\nexport {applyDefaultInsert, observers};\n');
    const {applyDefaultInsert, EditorView, observers} = await load('@codemirror/view');

    const units = str => Array.from({length: str.length}, (_, i) => str.charCodeAt(i)).join(',');
    const lines = doc => doc.toJSON().map(units).join('/');
    const selection = sel => `${sel.mainIndex}:` + sel.ranges.map(r => [r.anchor, r.head, r.assoc].join(':')).join(',');
    function run(name, {doc, ranges, main = 0, sep, policy = '-', blocks, edit, after, node, first = false}) {
        const extensions = [EditorState.allowMultipleSelections.of(true)];
        if (sep) extensions.push(EditorState.lineSeparator.of(sep));
        if (policy === 'readonly') extensions.push(EditorState.readOnly.of(true));
        if (policy === 'reject') extensions.push(EditorState.changeFilter.of(() => false));
        if (policy === 'atomic') extensions.push(EditorView.atomicRanges.of(() => RangeSet.of([new RangeValue().range(1, 3)])));
        const state = EditorState.create({doc: Text.of(doc), selection: S.create(ranges.map(r => typeof r === 'number' ? S.cursor(r) : S.range(...r)), main), extensions});
        let tr, offer;
        if (blocks) {
            const sel = state.selection.main;
            const view = {state, observer: {}, inputState: {composing: -1}, lineBlockAt(pos) {
                assert(pos === sel.from || pos === sel.to);
                return {from: blocks[pos === sel.to ? 1 : 0]};
            }, dispatch(spec) {
                assert.equal(tr, undefined);
                tr = this.state.update(spec);
                this.state = tr.state;
            }};
            observers.compositionupdate(view, {});
            assert.equal(view.inputState.composing, 0);
            assert.equal(view.inputState.compositionFirstChange, true);
            offer = `start:${blocks.join(':')}`;
        } else {
            const [from, to, payload] = edit;
            const insert = Text.of(payload);
            const view = {state, composing: true, inputState: {composing: 1, compositionFirstChange: first},
                fixtureCompositionNode: node && {from: node[0], to: node[1] + insert.length - (to - from)}};
            tr = applyDefaultInsert(view, {from, to, insert}, after && S.single(...after));
            offer = ['edit', from, to, Number(first), node?.join(',') ?? '-', after?.join(',') ?? '-', lines(insert)].join(':');
        }
        const edits = [];
        tr?.changes.iterChanges((from, to, _a, _b, insert) => edits.push(`${from}:${to}:${lines(insert)}`), true);
        const result = tr?.state ?? state;
        console.log([name, lines(state.doc), selection(state.selection), sep ? units(sep) : '-', policy, offer,
            edits.join(';'), lines(result.doc), selection(result.selection), Number(!!tr?.selection),
            tr?.annotation(Transaction.userEvent) ?? '-', Number(!!tr?.scrollIntoView)].join('\t'));
    }

    run('split-pair-and-lone-units', {doc: ['A💩x', 'B💩x', 'C!\udca9x', 'D\ud83dYx'], ranges: [2, 7, 12, 17],
        edit: [2, 3, ['\ud800\r\n', '\udc00']], after: [7, 4], first: true});
    run('node-edges', {doc: ['x x', 'x', 'x', 'x'], ranges: [1, 3, 5, 7, 9], main: 2,
        edit: [4, 5, ['安']], after: [5], node: [1, 6]});
    run('no-post-selection-uses-line', {doc: ['xx xx', 'xx', 'xx'], ranges: [2, 5, 8, 11],
        edit: [0, 2, ['中']], node: [0, 8]});
    run('fallback-line-at-head-not-to', {doc: ['xx', 'xx', 'xx'], ranges: [[4, 1], 5, 8],
        edit: [3, 4, ['中']], after: [4]});
    run('content-cr-is-not-lf', {doc: ['p\rx', 'q\nx', 'r\rx'], ranges: [3, 7, 11],
        edit: [1, 3, ['あ']], after: [2]});
    run('rendered-lf-can-match-stored-break', {doc: ['a', 'x', 'q\nx'], ranges: [3, 7],
        edit: [1, 3, ['あ']], after: [2]});
    run('wide-separator-sets-match-width', {doc: ['a', 'x', 'b||x', 'c', 'x'], ranges: [3, 8, 12], sep: '||',
        edit: [1, 3, ['\r', '\n']], after: [4]});
    run('ten-units-repeats', {doc: ['#0123456789', '#0123456789'], ranges: [11, 23],
        edit: [0, 1, ['!']], after: [11]});
    run('eleven-units-keeps-secondary-offset', {doc: ['#0123456789', '#0123456789'], ranges: [11, 23],
        edit: [0, 0, ['!']], after: [12]});
    run('candidate-before-start', {doc: ['a', 'ab'], ranges: [1, 4], main: 1,
        edit: [2, 4, ['中']], after: [3]});
    run('candidate-after-end', {doc: ['abcd', 'x'], ranges: [1, 6],
        edit: [2, 3, ['中']], after: [3]});
    run('shifted-selection-clamps-to-zero', {doc: ['abc', 'abc'], ranges: [1, 5], main: 1,
        edit: [4, 5, ['!']], after: [5, 0]});
    run('atomic-edge-drops-secondary', {doc: ['abcd', 'zz'], ranges: [2, 7], policy: 'atomic',
        edit: [3, 4, ['!']], after: [4, 2]});
    run('change-filter-sees-composition', {doc: ['x', 'x'], ranges: [1, 3], policy: 'reject',
        edit: [0, 1, ['\ud800']], after: [1], first: true});

    const start = {doc: ['a💩\r\n', 'next', '\ud800XYZ'], ranges: [[7, 2], [11, 13], 15]};
    run('start-crosses-blocks', {...start, blocks: [0, 6]});
    run('start-fold-joins-logical-lines', {...start, blocks: [0, 0]});
    run('start-read-only', {...start, blocks: [0, 6], policy: 'readonly'});
    run('start-primary-caret', {...start, blocks: [0, 6], main: 2});
    run('start-wrapped-one-block', {doc: ['ab💩cd'], ranges: [[1, 5]], blocks: [0, 0]});
} finally {
    rmSync(root, {recursive: true, force: true});
}
