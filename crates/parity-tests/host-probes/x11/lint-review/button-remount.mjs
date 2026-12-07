import {EditorView} from '@codemirror/view';
import {closeLintPanel, diagnosticCount, openLintPanel, setDiagnostics} from '@codemirror/lint';
const output = [];
const view = new EditorView({doc:'abc', parent:document.body, extensions:[EditorView.updateListener.of(u => {
    for (const tr of u.transactions) if (tr.docChanged || tr.selection)
        output.push(`action docChanged=${+tr.docChanged} select=${+!!tr.selection} reveal=${+tr.scrollIntoView}`);
})]});
view.dispatch(setDiagnostics(view.state,[{from:0,to:3,severity:'warning',message:'one',actions:[{name:'Fix',apply(v,from,to) {
    v.dispatch({changes:{from:to,insert:'!'}});
    v.dispatch({selection:{anchor:from,head:to+1},scrollIntoView:true});
    closeLintPanel(v); openLintPanel(v); v.focus();
}}]}]));
openLintPanel(view);
const button = view.dom.querySelector('.cm-panel-lint .cm-diagnosticAction');
globalThis.remountProbe = {
    point() { const r=button.getBoundingClientRect(); return {x:r.x+r.width/2,y:r.y+r.height/2}; },
    replaced() { return !button.isConnected && !!view.dom.querySelector('.cm-panel-lint .cm-diagnosticAction'); },
};
await new Promise(resolve => remountProbe.finish=resolve);
const {anchor,head}=view.state.selection.main;
output.push(`after doc=${view.state.doc} count=${diagnosticCount(view.state)} editorFocus=${+view.hasFocus}`,`selection=${anchor}:${head}`);
globalThis.nativeSupport=output;
view.destroy();
