// capture_browser_fixture.mjs <archives> <chrome> @codemirror/commands browser.mjs
import * as commands from '@codemirror/commands';
import {EditorState, EditorSelection, Transaction} from '@codemirror/state';
import {EditorView, Decoration, WidgetType, drawSelection, keymap, runScopeHandlers} from '@codemirror/view';
import {codeFolding, foldEffect} from '@codemirror/language';

const mixed = 'ab אבג cdEFGH\nHIDDEN\nIJ klm nopq אבג xyz\nab אבג cdEFGH';
const fold = [9, 23], widget = 28;
const box = (kind, width) => {
    const el = document.createElement('span');
    el.className = kind;
    el.style.cssText = `display:inline-block;width:${width}px;height:12px;background:navy`;
    return el;
};
const chip = new class extends WidgetType { toDOM() { return box('probe-chip', 44); } };
const output = [JSON.stringify({exports:Object.keys(commands)})];
const round = x => Math.round(x * 1000) / 1000;
const summary = state => [commands.undoDepth(state),commands.redoDepth(state),commands.canUndoSelection(state),commands.canRedoSelection(state)];
output.push(JSON.stringify({plainHistory:summary(EditorState.create())}));
for (const [name,width,folded,chipOn,starts,keys] of [
    ['joined',96,true,true,[4,34],['End','Shift-Home','Ctrl-u','Alt-u']],
    ['no-fold',96,false,true,[4,34],['End','Shift-Home']],
    ['no-widget',96,true,false,[4,34],['End','Shift-Home']],
    // The trailing space now fits on the Hebrew row in *both* engines.
    ['no-widget-room',104,true,false,[4,34],['End','Shift-Home']],
    ['wide',260,true,true,[4,34],['End','Shift-Home']],
    ['rtl-base',84,false,false,[5,21],['ArrowLeft','Shift-ArrowRight','End','Shift-Home']],
    ['rtl-step',96,true,true,[4,45],['ArrowRight','Shift-ArrowLeft']],
    ['add-across-fold',96,true,true,[1,42],['Ctrl-Alt-ArrowDown']],
    ['vertical',96,true,true,[1,42],['ArrowDown','Shift-ArrowUp']],
    ['vertical-next-edge',96,true,true,[2,43],['ArrowDown','Shift-ArrowUp']],
    ['wrap-affinity',96,true,true,[4,42],['End','End']],
]) {
    const rtl=name==='rtl-base', doc=rtl?'אבג abc DEF דהו\nאבג abc DEF דהו':mixed;
    const extensions = [commands.history(),keymap.of([...commands.defaultKeymap,...commands.historyKeymap]),
        EditorState.allowMultipleSelections.of(true),EditorView.lineWrapping,drawSelection(),
        codeFolding({preparePlaceholder:() => null, placeholderDOM:() => box('probe-fold',16)}),
        EditorView.theme({'&': {width:`${width}px`}, '.cm-content':{direction:rtl?'rtl':'ltr',font:'16px Arial, Liberation Sans, sans-serif',lineHeight:'24px',padding:'0'},'.cm-line':{padding:'0'}})];
    if (chipOn) extensions.push(EditorView.decorations.of(Decoration.set([Decoration.widget({widget:chip,side:1}).range(widget)])));
    const view = new EditorView({parent:document.body,state:EditorState.create({doc,extensions,
        selection:EditorSelection.create(starts.map(p=>EditorSelection.cursor(p)),1)})});
    if (folded) view.dispatch({effects:foldEffect.of({from:fold[0],to:fold[1]})});
    const origin = view.contentDOM.getBoundingClientRect();
    const xy = rect => [round(rect.left-origin.left),round(rect.top-origin.top),round(rect.right-rect.left),round(rect.bottom-rect.top)];
    const bounds = selector => {const el=view.dom.querySelector(selector);return el ? xy(el.getBoundingClientRect()) : null};
    const rows=[]; let top;
    for(let i=0;i<doc.length;i++) {
        if (folded && i>=fold[0] && i<fold[1]) continue;
        const r=view.coordsAtPos(i,1);
        // A widget's top is not a row boundary. Record changes of row by
        // checking vertical overlap with the preceding caret rectangle.
        if (!top || r.top >= top.bottom || r.bottom <= top.top) rows.push([i,...xy(r)]);
        top=r;
    }
    const steps = [];
    const dispatch = view.dispatch.bind(view); let transactions=[];
    view.dispatch = (...args) => {const tr = args[0]; transactions.push([tr.annotation(Transaction.userEvent),tr.scrollIntoView]); dispatch(...args);};
    for(const chord of keys) {
        const parts=chord.split('-'), key=parts.pop();
        const handled=runScopeHandlers(view,new KeyboardEvent('keydown',{key,ctrlKey:parts.includes('Ctrl'),shiftKey:parts.includes('Shift'),altKey:parts.includes('Alt')}),'editor');
        const sel=view.state.selection;
        steps.push({chord,handled,transactions,main:sel.mainIndex,history:summary(view.state),
            ranges:sel.ranges.map(r=>[r.anchor,r.head,r.assoc,r.bidiLevel,r.goalColumn??null]),
            carets:sel.ranges.map(r=>xy(view.coordsAtPos(r.head,r.assoc||1)))});
        transactions=[];
    }
    // Let the installed selection layer measure and draw the final selection.
    await new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(resolve)));
    const areas=Array.from(view.dom.querySelectorAll('.cm-selectionBackground'),n=>n.getBoundingClientRect());
    const samples=[];
    for (const pos of rtl ? [1,5,9,17,21,25] : [1,4,25,30,34,38,45]) {
        const {node,offset}=view.domAtPos(pos);
        if(node.nodeType!==Node.TEXT_NODE || node.data[offset]!==doc[pos]) continue;
        const range=document.createRange(); range.setStart(node,offset); range.setEnd(node,offset+1);
        const r=range.getBoundingClientRect(), x=(r.left+r.right)/2, y=(r.top+r.bottom)/2;
        samples.push([pos,round(x-origin.left),round(y-origin.top),areas.some(a=>a.left<=x&&x<a.right&&a.top<=y&&y<a.bottom)]);
    }
    output.push(JSON.stringify({name,doc,width,rtl,samples,fold:folded?fold:null,widget:chipOn?widget:null,starts,rows,
        foldBox:bounds('.probe-fold'),widgetBox:bounds('.probe-chip'),steps}));
    view.destroy();
}
globalThis.nativeSupport=output;
