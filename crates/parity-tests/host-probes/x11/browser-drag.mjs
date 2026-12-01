import {history, historyKeymap, redoDepth, undoDepth} from '@codemirror/commands';
import {Transaction} from '@codemirror/state';
import {drawSelection, dropCursor, EditorView, keymap} from '@codemirror/view';
import {oneDark} from '@codemirror/theme-one-dark';

if (/Mac/u.test(navigator.platform)) throw Error('Expected Control-copy platform');
const trace = [];
let last = '-', starts = 0, overs = 0, drops = 0;
const view = new EditorView({
    doc:'aé b',selection:{anchor:1,head:2},parent:document.body,
    extensions:[oneDark,drawSelection({cursorBlinkRate:0}),dropCursor(),history(),keymap.of(historyKeymap),
        EditorView.domEventObservers({
            dragstart(event) { if (event.isTrusted) starts++; },
            dragover(event) { if (event.isTrusted) overs++; },
            drop(event) { if (event.isTrusted) drops++; },
        }),
        EditorView.updateListener.of(update => {
            for (const tr of update.transactions) {
                const tag = tr.annotation(Transaction.userEvent);
                if (tag) last = tag;
            }
        }),
    ],
});
view.focus();
const bytes = pos => new TextEncoder().encode(view.state.sliceDoc(0,pos)).length;
const cursor = () => view.scrollDOM.querySelector('.cm-dropCursor');
function report(name, detail='-') {
    const {state} = view, {main} = state.selection;
    let at = '-';
    const marker = cursor();
    if (marker) {
        const bounds = marker.getBoundingClientRect();
        const position = view.posAtCoords({x:bounds.left,y:(bounds.top+bounds.bottom)/2},false);
        if (!(bounds.height>0) || position == null) throw Error('Drop cursor has no measured hit');
        at = bytes(position);
    }
    trace.push(`drag=${name} text=${state.doc} anchor=${bytes(main.anchor)} head=${bytes(main.head)} cursor=${at} history=${undoDepth(state)}:${redoDepth(state)} event=${last} detail=${detail} focused=${view.hasFocus}`);
}
globalThis.dragProbe = {
    report,
    hasCursor() { return Boolean(cursor()?.getBoundingClientRect().height); },
    points() {
        const a = view.coordsAtPos(1,1), b = view.coordsAtPos(2,-1), end = view.coordsAtPos(view.state.doc.length,-1);
        const y = (a.top+a.bottom)/2;
        return {start:{x:(a.left+b.left)/2,y},target:{x:end.left+.2,y}};
    },
    sample() {
        const color = getComputedStyle(cursor()).borderLeftColor.match(/\d+/g).slice(0,3)
            .map(value=>Number(value).toString(16).padStart(2,'0')).join('');
        trace.unshift(`paint=drop-cursor value=#${color}`);
    },
    finish() {
        if (starts !== 3 || overs < 3 || drops !== 2) throw Error(`Expected trusted drags, got ${starts}/${overs}/${drops}`);
        const payload = new TextEncoder().encode(trace.join('\n')+'\n');
        document.getElementById('capture').textContent = btoa(String.fromCharCode(...payload));
    },
};
