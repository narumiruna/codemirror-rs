// node crates/parity-tests/tests/fixtures/utf16_view_viewport.mjs <archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, readFileSync, rmSync, writeFileSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

const root = mkdtempSync(join(tmpdir(), 'codemirror-unit-view-viewport.'));
const units = s => Array.from({length: s.length}, (_, i) => s.charCodeAt(i));
try {
    const {install, load} = pinnedModules(resolve(process.argv[2]), root);
    const {url} = install('@codemirror/view');
    const source = readFileSync(url, 'utf8');
    assert.ok(source.includes('    computeVisibleRanges(changes) {'));
    writeFileSync(url, source + '\nexport { ViewState };\n');
    const {EditorState, Text} = await load('@codemirror/state');
    const {Decoration, ViewState, ViewUpdate} = await load('@codemirror/view');
    const hide = Decoration.replace({});
    let state = EditorState.create({doc: Text.of(['A😀a' + '-'.repeat(24) + 'x\ud800Z' + '~'.repeat(24), 'tail'])});
    const layout = Object.assign(Object.create(ViewState.prototype), {
        viewport: {from: 0, to: state.doc.length}, visibleRanges: [], lineGaps: [], stateDeco: [],
    });
    layout.computeVisibleRanges();
    const raw = doc => doc.toJSON().map(units);
    console.log(JSON.stringify({initial: raw(state.doc)}));
    const range = ({from, to}) => [from, to];
    function capture(name, tr, interval, hidden) {
        const old = state;
        if (tr) {
            state = tr.state;
            const map = ({from, to}) => ({from: tr.changes.mapPos(from, -1), to: tr.changes.mapPos(to, 1)});
            layout.viewport = map(layout.viewport);
            layout.stateDeco = layout.stateDeco.map(set => set.map(tr.changes));
        } else {
            layout.viewport = {from: interval[0], to: interval[1]};
            layout.stateDeco = [Decoration.set(hidden.map(([from, to]) => hide.range(from, to)))];
        }
        const report = ViewUpdate.create({state: old}, state, tr ? [tr] : []);
        report.flags = layout.computeVisibleRanges(tr?.changes);
        console.log(JSON.stringify({name, lines: raw(state.doc),
            interval: range(layout.viewport), visible: layout.visibleRanges.map(range),
            flags: [report.viewportChanged, report.viewportMoved, report.geometryChanged],
            changes: tr ? JSON.stringify(tr.changes.toJSON()) : null}));
    }
    capture('declare two hidden spans and start inside a pair', null, [2, state.doc.length - 5], [[4, 28], [31, 55]]);
    capture('insert a lone high surrogate inside the displayed pair',
        state.update({changes: {from: 2, insert: '\ud83d'}}));
    capture('insert a low surrogate before the viewport', state.update({changes: {from: 0, insert: '\udc00'}}));
    capture('delete the first hidden span and join its visible neighbors', state.update({changes: {from: 6, to: 30}}));
    capture('change the enclosing interval inside the remaining hidden span', null, [3, 32], [[9, 33]]);
    capture('move a visible edge without editing the document', null, [4, 32], [[9, 33]]);
    capture('delete all content', state.update({changes: {from: 0, to: state.doc.length}}));
    capture('populate an empty viewport', state.update({changes: {from: 0, insert: Text.of(['\ud800', 'w'])}}));
} finally {
    rmSync(root, {recursive: true, force: true});
}
