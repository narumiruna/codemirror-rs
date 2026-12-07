import {EditorState, EditorSelection} from '@codemirror/state';
import {EditorView,keymap,runScopeHandlers} from '@codemirror/view';
import * as c from '@codemirror/commands';

const rtl = 'אב  abc.你好世界 .abc  אב', ltr = '你好世界 ภาษาไทย 你好世界';
const rows = [];
const segment = Intl.Segmenter.prototype.segment;
let calls;
Intl.Segmenter.prototype.segment = function(text) {
    const segments = segment.call(this,text);
    calls.push([text, Array.from(segments,s => s.index)]);
    return segments;
};
try {
    for (const [id,doc,spans] of [
        ['selectSubwordForward',rtl,[[4,12]]], ['selectSubwordForward',rtl,[[3,13]]],
        ['selectSubwordForward',rtl,[[2,12]]], // linear-step guard does not match
        ['cursorSubwordForward',ltr,[[0,0],[13,13]]], ['cursorSubwordBackward',ltr,[[4,4],[17,17]]],
        ['selectSubwordForward',ltr,[[0,0],[13,13]]], ['selectSubwordBackward',ltr,[[4,4],[17,17]]],
        ['cursorSubwordForward',ltr,[[5,5]]], // Thai alone does not trigger the Commands segmenter
        ['cursorGroupForward',ltr,[[0,0],[13,13]]], ['cursorGroupForwardWin',ltr,[[0,0],[13,13]]],
        ['selectGroupBackward',ltr,[[4,4],[17,17]]], ['selectGroupLeft',rtl,[[12,12]]]
    ]) {
        const direction = doc===rtl?'rtl':'ltr';
        const view = new EditorView({parent:document.body,state:EditorState.create({doc,
            selection:EditorSelection.create(spans.map(([a,h])=>EditorSelection.range(a,h)),spans.length-1),
            extensions:[keymap.of([{key:'F2',run:c[id]}]),EditorState.allowMultipleSelections.of(true),
                EditorView.theme({'.cm-content':{direction}})]})});
        view.coordsAtPos(0); // resolve the mounted paragraph direction before dispatch
        calls=[];
        const handled=runScopeHandlers(view,new KeyboardEvent('keydown',{key:'F2'}),'editor');
        const s=view.state.selection;
        rows.push(JSON.stringify({id,doc,direction,spans,handled,calls,main:s.mainIndex,ranges:s.ranges.map(r=>[r.anchor,r.head,r.assoc,r.bidiLevel])}));
        view.destroy();
    }
} finally { Intl.Segmenter.prototype.segment = segment; }
globalThis.nativeSupport=rows;
