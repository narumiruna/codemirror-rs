import {minimalSetup, EditorView} from 'codemirror';
import {undoDepth} from '@codemirror/commands';

const doc = 'a אבג z';
const view = new EditorView({
    doc, selection: {anchor:0}, parent: document.body,
    extensions: [minimalSetup, EditorView.theme({
        '&': {backgroundColor:'white'},
        '.cm-content': {padding:0},
        '.cm-line': {padding:0},
        '.cm-scroller': {fontFamily:'"DejaVu Sans Mono", monospace', fontSize:'18px', lineHeight:'28px'},
    })],
});
const events = [];
const paint = [];
const byte = offset => new TextEncoder().encode(doc.slice(0,offset)).length;
function glyph(at) {
    const start = view.domAtPos(at), end = view.domAtPos(at+1);
    const range = document.createRange();
    range.setStart(start.node,start.offset);
    range.setEnd(end.node,end.offset);
    const box = range.getBoundingClientRect();
    if (!box.width) throw Error('expected a shaped glyph');
    return box;
}
function report(label) {
    view.observer.flush();
    view.measure();
    const {anchor,head} = view.state.selection.main;
    events.push(`event=${label} text=${view.state.doc.toString()} anchor=${byte(anchor)} head=${byte(head)} undo=${undoDepth(view.state)} bidi`);
}
function sample(label, at) {
    const box = glyph(at);
    const x = box.left + box.width / 2;
    const match = Array.from(view.dom.querySelectorAll('.cm-selectionBackground')).find(element => {
        const rect = element.getBoundingClientRect();
        return x >= rect.left && x < rect.right;
    });
    const css = getComputedStyle(match ?? view.dom).backgroundColor;
    const hex = css.match(/\d+/g).slice(0,3).map(byte => Number(byte).toString(16).padStart(2,'0')).join('');
    paint.push(`paint=${label} value=#${hex}`);
}
view.focus();
report('f2');
let finish;
const capture = new Promise(resolve => { finish = resolve; });
globalThis.bidiOracle = {
    hit() {
        const target = glyph(3);
        if (!(glyph(4).left < target.left && target.left < glyph(2).left)) throw Error('expected visual Hebrew order');
        return {x:target.left + target.width/4, y:target.top + target.height/2};
    },
    report,
    sample() {
        sample('bidi-selected', 3);
        sample('bidi-adjacent', 4);
    },
    split() {
        sample('bidi-split-left', 3);
        sample('bidi-split-gap', 2);
        sample('bidi-split-right', 5);
    },
    finish,
};
await capture;
globalThis.nativeSupport = [...paint,...events];
view.destroy();
