// capture_browser_fixture.mjs <archives> <chrome> @codemirror/commands <this file>
import {EditorState, EditorSelection, RangeSet, RangeValue} from '@codemirror/state';
import {EditorView} from '@codemirror/view';
import * as commands from '@codemirror/commands';

const atom = new class extends RangeValue {};
const rows = [];
for (const [command, doc, starts, atoms] of [
    ['cursorLineBoundaryForward', 'abcdefghijklmnopqrstuvwx', [2,11], []],
    ['selectLineBoundaryBackward', 'abcdefghijklmnopqrstuvwx', [4,11], []],
    ['cursorLineBoundaryForward', 'abcdefghijklmnopqrstuvwx', ['8:-1','16:-1'], []],
    ['deleteLineBoundaryForward', 'abcdefghijklmnopqrstuvwx', ['8:-1','16:-1'], []],
    ['deleteLineBoundaryForward', 'abcdefghijklmnopqrstuvwx', [2,11], [[7,10]]],
    ['cursorSubwordForward', '你好世界 abc 你好世界', [0,9], []],
    ['selectSubwordBackward', '你好世界 abc 你好世界', [4,13], []],
    ['cursorSubwordForward', '你好世界 abc 你好世界', [0,9], [[3,6]]],
    ['deleteGroupForwardWin', 'one two three four', [0,8], [[3,6]]],
]) {
    const view = new EditorView({parent: document.body, state: EditorState.create({doc,
        selection: EditorSelection.create(starts.map(s => {
            const [pos, assoc = 0] = String(s).split(':').map(Number);
            return EditorSelection.cursor(pos, assoc);
        }), 1),
        extensions: [EditorState.allowMultipleSelections.of(true), EditorView.lineWrapping,
            EditorView.theme({'&': {width:'8.5ch', font:'16px monospace'},
                '.cm-content':{padding:'0', font:'inherit'}, '.cm-line':{padding:'0'}}),
            EditorView.atomicRanges.of(() => RangeSet.of(atoms.map(([a,b]) => atom.range(a,b))))]})});
    const lines = [];
    let last;
    for (let i = 0; i < doc.length; i++) {
        const top = view.coordsAtPos(i, 1).top;
        if (top !== last) lines.push(i);
        last = top;
    }
    let edit;
    const dispatched = view.dispatch.bind(view);
    view.dispatch = tr => { edit = tr.changes.toJSON(); dispatched(tr); };
    if (!commands[command](view)) throw new Error(command);
    const sel = view.state.selection;
    rows.push([command, doc, starts, atoms.map(([a,b])=>`${a}:${b}`), lines,
        JSON.stringify(edit), view.state.doc.toString(), sel.mainIndex,
        sel.ranges.map(r=>`${r.anchor}:${r.head}:${r.assoc}`)].join('\t'));
    view.destroy();
}
globalThis.nativeSupport = rows;
