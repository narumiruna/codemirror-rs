// Two view-dependent callbacks that state-only source and action APIs cannot express directly.
import {EditorView} from '@codemirror/view';
import {diagnosticCount, forceLinting, linter, openLintPanel, setDiagnosticsEffect} from '@codemirror/lint';

const output=[];
let ready;
const published=new Promise(resolve=>{ready=resolve});
const view=new EditorView({parent:document.body,doc:'abc',extensions:[
    linter(view=>{
        const [{from,to}]=view.visibleRanges;
        output.push(`source visible=${from}..${to}`);
        return [{from,to,severity:'warning',message:'one',actions:[{name:'Fix',apply(view,from,to){
            view.dispatch({changes:{from:to,insert:'!'}});
            view.dispatch({selection:{anchor:from,head:to+1},scrollIntoView:true});
            view.focus();
        }}]}];
    },{delay:60000}),
    EditorView.updateListener.of(u=>{
        for(const tr of u.transactions){
            if(tr.effects.some(e=>e.is(setDiagnosticsEffect))) ready();
            if(tr.docChanged || tr.selection) output.push(`action docChanged=${+tr.docChanged} select=${+!!tr.selection} reveal=${+tr.scrollIntoView}`);
        }
    }),
]});
forceLinting(view); await published;
openLintPanel(view);
view.dom.querySelector('.cm-panel-lint ul').dispatchEvent(new KeyboardEvent('keydown',{keyCode:70,bubbles:true,cancelable:true}));
output.push(`after doc=${view.state.doc} count=${diagnosticCount(view.state)} editorFocus=${+view.hasFocus}`);
globalThis.nativeSupport=output;
view.destroy();
