// Use capture_browser_fixture.mjs with the pinned Commands archive.
import {EditorState, EditorSelection, Transaction} from '@codemirror/state';
import {EditorView, keymap, runScopeHandlers} from '@codemirror/view';
import * as c from '@codemirror/commands';

const doc = 'ab\ncd\nef\ngh\nij';
const fields = {history: c.historyField};
const rows = [];
for (const [direction, spans, main, replace, crossed = false, copy = false, deny = false] of [
    ['Down', [1,7,14], 2, false], ['Down', [1,7,14], 2, true],
    ['Up', [1,6], 1, false], ['Up', [1,6], 1, true],
    ['Up', [1,6,13], 1, false], ['Down', [1,7,14], 1, false],
    ['Down', [13,14], 1, false],
    // Wire import retains input order and overlaps. These are not JS object tricks.
    ['Down', [[7,8],[4,5]], 1, false], ['Up', [[4,8],[6,4]], 0, false],
    ['Up', [[9,11],[1,2]], 0, false], ['Up', [[9,11],[1,2]], 0, true],
    ['Down', [[7,8],[4,5],14], 2, false], ['Down', [[7,8],[4,5],14], 2, true],
    ['Down', [[8,3]], 0, false, true], ['Down', [[5,0]], 0, false, true],
    ['Down', [[7,8],[4,5]], 1, false, false, true],
    ['Down', [1,7,14], 2, false, false, false, true], ['Down', [1,7,14], 2, true, false, false, true],
]) {
    const ranges = spans.map(s => typeof s == 'number' ? {anchor:s,head:s} : {anchor:s[0],head:s[1]});
    const selection = {ranges,main};
    const traces = [];
    function trace(at, tr) {
        traces.push([at, tr.changes.toJSON(), tr.selection?.toJSON(), !!tr.selection?.main,
            tr.annotation(Transaction.userEvent), tr.scrollIntoView]);
    }
    const extensions = [c.history(), keymap.of(c.defaultKeymap), EditorState.allowMultipleSelections.of(true),
        EditorState.changeFilter.of(tr => { if (deny) trace('deny',tr); return !deny; }),
        EditorState.transactionFilter.of(tr => {
            trace('filter', tr);
            return replace ? {changes:{from:0,insert:'!'},selection:{anchor:1},userEvent:'repair'} : tr;
        }), EditorState.transactionExtender.of(tr => {trace('extend', tr); return null;})];
    const view = new EditorView({parent:document.body, state: crossed
        ? EditorState.create({doc,selection:EditorSelection.create(ranges.map(r => EditorSelection.undirectionalRange(r.anchor,r.head)),main),extensions})
        : EditorState.fromJSON({doc,selection},{extensions}),
        dispatchTransactions(trs, v) { trace('dispatch', trs[0]); v.update(trs); }});
    let result;
    try { result = runScopeHandlers(view, new KeyboardEvent('keydown',{key:'Arrow'+direction,altKey:true,shiftKey:copy}), 'editor'); }
    catch(e) { result = e.name; }
    rows.push(JSON.stringify({direction,selection,replace,crossed,copy,deny,result,traces,after:view.state.toJSON(fields)}));
    view.destroy();
}
globalThis.nativeSupport = rows;
