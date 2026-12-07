// Integration boundary: reading a missing-main result with stock setup fields installed.
import {basicSetup, minimalSetup} from 'codemirror';
import {EditorSelection, EditorState} from '@codemirror/state';
import {EditorView, keymap, runScopeHandlers} from '@codemirror/view';
import {defaultKeymap, invertedEffects, undoDepth} from '@codemirror/commands';
const rows=[];
for (const preset of ['minimal','basic']) for (const read of [false,true]) {
    const trace=[];
    const view=new EditorView({parent:document.body, state:EditorState.create({doc:'ab\ncd\nef\ngh\nij',
        selection:EditorSelection.create([1,7,14].map(p=>EditorSelection.cursor(p)),2), extensions:[preset==='basic'?basicSetup:minimalSetup, EditorState.allowMultipleSelections.of(true), keymap.of(defaultKeymap),
            invertedEffects.of(tr=>{trace.push(['invert',tr.newSelection.mainIndex]);return [];}),
            EditorState.transactionFilter.of(tr=>{
                trace.push(['filter',tr.selection.mainIndex]);
                if(read) trace.push(['depth',undoDepth(tr.state)]);
                return {selection:{anchor:1}};
            })]})});
    let outcome;
    try {outcome=runScopeHandlers(view,new KeyboardEvent('keydown',{key:'ArrowDown',altKey:true}),'editor');}
    catch(e){outcome=e.name;}
    rows.push(JSON.stringify({preset,read,trace,outcome,after:view.state.toJSON()}));
    view.destroy();
}
globalThis.nativeSupport=rows;
