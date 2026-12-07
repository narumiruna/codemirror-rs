// Capture with capture_browser_fixture.mjs, @codemirror/lint, and @codemirror/lang-json.
import {jsonParseLinter} from '@codemirror/lang-json';
import {diagnosticCount, forEachDiagnostic, lintGutter, linter, setDiagnostics, nextDiagnostic} from '@codemirror/lint';
import {EditorState} from '@codemirror/state';
import {EditorView} from '@codemirror/view';
const captures=[];
const doc='?at line 1 column 0', diagnostic=(pos,label)=>({from:pos,to:pos,severity:'error',message:label});
for(const mode of ['single','same','mixed','first-4','drop','gutter','gutter-filter']) {
    const raw=jsonParseLinter()({state:EditorState.create({doc})})[0];
    const ds=[Object.assign({},raw,{message:'a'})];
    if(mode==='same'||mode==='mixed'||mode==='drop'||mode.startsWith('gutter')) ds.push(diagnostic(-1,'b'));
    if(mode==='mixed'||mode==='drop'||mode.startsWith('gutter')) ds.push(diagnostic(0,'z'),diagnostic(4,'p'));
    if(mode==='first-4')ds.push(diagnostic(4,'p'));
    const received=[],gutter=[];
    const filter=(ds)=>{received.push(ds.map(d=>[d.from,d.to,d.message]));return mode==='drop'?ds.filter(d=>d.from>=0):ds};
    const extensions=[linter(()=>ds,{delay:10000,autoPanel:true,markerFilter:filter})];
    if(mode.startsWith('gutter'))extensions.push(lintGutter({markerFilter:list=>{gutter.push(list.map(d=>d.message));return mode==='gutter-filter'?list.filter(d=>d.from>=0):list}}));
    const view=new EditorView({doc,parent:document.body,extensions}), rows=[];
    const sample=(step,err=null)=>{const visible=[];forEachDiagnostic(view.state,(d,a,b)=>visible.push([d.message,a,b,d.from,d.to]));const labels=Array.from(view.dom.querySelectorAll('.cm-panel-lint .cm-diagnosticText'),e=>e.textContent);rows.push({step,err,count:diagnosticCount(view.state),visible,panel:!!view.dom.querySelector('.cm-panel-lint'),labels,selected:view.state.selection.main.head});};
    try {
        const apply=(step,fn)=>{try{fn();sample(step)}catch(e){if(!(e instanceof RangeError))throw e;sample(step,'RangeError')}};
        apply('set',()=>view.dispatch(setDiagnostics(view.state,ds)));
        apply('next',()=>nextDiagnostic(view));
        apply('tail',()=>view.dispatch({changes:{from:doc.length,insert:'t'}}));
        apply('insert',()=>view.dispatch({changes:{from:0,insert:'aa'}}));
        apply('delete',()=>view.dispatch({changes:{from:0,to:6}}));
        apply('replace-list',()=>view.dispatch(setDiagnostics(view.state,[diagnostic(0,'valid')])));
        apply('clear',()=>view.dispatch(setDiagnostics(view.state,[])));
        captures.push(JSON.stringify({mode,received,gutter,rows}));
    } finally {view.destroy();}
}
globalThis.nativeSupport=captures;
