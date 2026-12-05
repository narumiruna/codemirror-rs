// node crates/view/tests/fixtures/utf16_view_input.mjs /tmp/java-assigned-pins.10yGCH
// View revision 83a9e9e8ad2827fde3f12b4fb2ccec6630404742
// State revision 651084c8a322b3a19b2bb3e00eee7d4a61d641af
import assert from 'node:assert/strict';
import {execFileSync} from 'node:child_process';
import {createHash} from 'node:crypto';
import {appendFileSync, mkdirSync, mkdtempSync, readFileSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {pathToFileURL} from 'node:url';

const pins = [
    ['@codemirror/view', '6.44.0', 'kAUekx35l9u64jW/NzdO054l80lz+ri+Z5ZFS+dMpMrCbG5pFiTz58twWcWghzBEInWno0SPaURNSCnHHvipnQ=='],
    ['@codemirror/state', '6.7.6', 'kAz+AncRtKuIknedxT1bq4XwXv4UowhbkHU1myPrtVb/jZtImWuV5BXzv5vK6i3kYACsdiZiQKFQQ5Mq7elW8w=='],
    ['@marijn/find-cluster-break', '1.0.4', 'Wy0V7+SGUjnF9/TkiM1hKVDPj7jKXduPNboMVtHTA8dySMURWqfg/JZ9E2Sq8JgSJmkl7k7Qe9FLeMSrSraWmQ=='],
    ['style-mod', '4.1.5', 'WQ2llCZa9sZSkJA+aOwpg5DkfbAXFKGh//t3MRTBeruFiSBC+GXUmbBzrw3bXyboCWAbtCW9InDfBsXrRD/rAg=='],
    ['crelt', '1.0.7', 'aK6BbWfhf4U/wCcLHKPJl/xa6VkVstRaPywWtMKGwuOLc/wZTyQYuoxgvZnNsBvv7Kg3YTBQYYBCggcviQczuA=='],
    ['w3c-keyname', '2.2.8', 'dpojBhNsCNN7T82Tm7k26A6G9ML3NkhDsnw9n/eoxSRlVBB4CEtIQ/KTCLI2Fwf3ataSXRhYFkQi3SlnFwPvPQ=='],
];
const root = mkdtempSync(join(tmpdir(), 'stock-view-input-'));
try {
    for (const [name, version, digest] of pins) {
        const archive = join(process.argv[2], name.replace('/', '__'), `${name.split('/').at(-1)}-${version}.tgz`);
        assert.equal(createHash('sha512').update(readFileSync(archive)).digest('base64'), digest, name);
        const dir = join(root, 'node_modules', name);
        mkdirSync(dir, {recursive: true});
        execFileSync('tar', ['-xf', archive, '--strip-components=1', '-C', dir]);
        const pkg = JSON.parse(readFileSync(join(dir, 'package.json')));
        assert.equal(pkg.name, name);
        assert.equal(pkg.version, version);
    }
    const modulePath = name => join(root, 'node_modules/@codemirror', name, 'dist/index.js');
    // Expose the private function without changing its body. The stub below
    // supplies a routed ordinary edit; real View and State run the handler chain.
    appendFileSync(modulePath('view'), '\nexport {applyDOMChangeInner};\n');
    const {applyDOMChangeInner, EditorView} = await import(pathToFileURL(modulePath('view')));
    const {EditorSelection: S, EditorState, Prec, RangeSet, RangeValue, Text, Transaction} =
        await import(pathToFileURL(modulePath('state')));
    const handler = fn => EditorView.inputHandler.of(fn);
    function run(name, {doc, selection, from, to, insert, after = null, extensions = [], log = []}) {
        const state = EditorState.create({doc, selection, extensions: [EditorState.allowMultipleSelections.of(true), ...extensions]});
        const transactions = [];
        const view = {state, composing: false, inputState: {composing: -1}, dispatch(tr) {
            assert.equal(tr.startState, this.state);
            transactions.push(tr);
            this.state = tr.state;
        }};
        assert.equal(applyDOMChangeInner(view, {from, to, insert}, after), true);
        const units = str => Array.from({length: str.length}, (_, i) => str.charCodeAt(i));
        const lines = view.state.doc.toJSON().map(line => units(line).join(',')).join('/');
        const sel = view.state.selection;
        const ranges = sel.ranges.map(r => [r.anchor, r.head, r.assoc].join(':')).join(',');
        const tr = transactions[0];
        console.log([name, log.join(','), transactions.length, lines, `${sel.mainIndex}:${ranges}`,
            Number(!!tr?.selection), tr?.annotation(Transaction.userEvent) ?? '-', Number(!!tr?.scrollIntoView)].join('\t'));
    }

    const doc = Text.of(['A\ud83d\udca9BC', 'xyz']);
    const selection = S.create([S.range(5, 0), S.range(7, 9)]);
    run('repeat', {doc, selection, from: 2, to: 4, insert: Text.of(['\ud800']), after: S.single(3)});
    const exact = {doc, selection, from: 2, to: 3, insert: Text.of(['\udc00\r', 'q'])};
    run('exact', {...exact, to: 4, after: S.single(4, 2), extensions: [EditorState.lineSeparator.of('||')]});
    run('map', exact);
    run('reparse', {doc: Text.of(['AB', 'CD']), selection: S.single(0, 5),
        from: 2, to: 4, insert: Text.of(['||\ud800']), extensions: [EditorState.lineSeparator.of('||')]});
    run('atomic', {doc: 'abcd', selection: S.single(2), from: 3, to: 4, insert: Text.of(['!']),
        after: S.single(4, 2), extensions: [EditorView.atomicRanges.of(() => RangeSet.of([new RangeValue().range(1, 3)]))]});

    for (const decision of ['consume', 'default', 'pass', 'propose']) {
        const log = [];
        let first;
        run(decision, {doc, selection, from: 2, to: 3, insert: Text.of(['\ud800']), log, extensions: [
            handler((view, from, to, text, insert) => {
                log.push('middle');
                assert.equal(insert(), first);
                if (decision === 'default') view.dispatch(first);
                if (decision === 'propose') view.dispatch(view.state.update({changes: {from: 0, insert: '!'}, userEvent: 'custom'}));
                return decision !== 'pass';
            }),
            Prec.high(handler((view, from, to, text, insert) => {
                log.push('high');
                assert.deepEqual([from, to, text], [2, 3, '\ud800']);
                if (decision === 'consume') return true;
                first = insert();
                assert.equal(insert(), first);
                assert.equal(first.startState, view.state);
                return false;
            })),
            handler(() => { log.push('last'); return false; }),
            EditorState.changeFilter.of(() => { log.push('changes'); return true; }),
            EditorState.transactionFilter.of(tr => { log.push('filter'); return tr; }),
            EditorState.transactionExtender.of(() => { log.push('extend'); return null; }),
        ]});
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
