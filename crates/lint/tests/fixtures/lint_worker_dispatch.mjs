// Run with capture_browser_fixture.mjs and the verified @codemirror/lint archive.
import {EditorState, StateEffect} from '@codemirror/state';
import {EditorView} from '@codemirror/view';
import {diagnosticCount, forEachDiagnostic, forceLinting, linter, setDiagnosticsEffect} from '@codemirror/lint';

const transcript=[];
const task=()=>new Promise(resolve=>setTimeout(resolve,0));
for(const scenario of ['selection','remove','replace-equal']) {
    const rows=['A','B'].map((message,i)=>({from:i,to:i+1,message,severity:'warning'}));
    const resolvers=[], publications=[];
    const observe=EditorView.updateListener.of(u=>{
        for(const tr of u.transactions) for(const e of tr.effects) if(e.is(setDiagnosticsEffect)) {
            publications.push(`${e.value.map(d=>rows.indexOf(d)).join(',')}/${tr.effects.length}/${+tr.docChanged}/${+!!tr.selection}/${+tr.scrollIntoView}`);
        }
    });
    const view=new EditorView({parent:document.body,doc:'ab',extensions:[observe,EditorState.readOnly.of(true),
        ...rows.map(()=>linter(()=>new Promise(r=>resolvers.push(r)),{delay:60000}))]});
    forceLinting(view); forceLinting(view);
    if(resolvers.length!==2) throw Error('force started duplicate or missing sources');
    // The pending sources captured the view's old document, not its extensions.
    if(scenario==='selection') view.dispatch({selection:{anchor:1}});
    else view.dispatch({effects:StateEffect.reconfigure.of([observe,EditorState.readOnly.of(true)])});
    if(scenario==='replace-equal') view.dispatch({changes:{from:0,to:1,insert:'a'}});
    const report=phase=>{
        const active=[];
        forEachDiagnostic(view.state,(d,from,to)=>active.push(`${rows.indexOf(d)}:${from}..${to}`));
        transcript.push([scenario,phase,publications.splice(0).join(';')||'-',diagnosticCount(view.state),active.join(',')||'-'].join('\t'));
    };
    resolvers[1]([rows[1]]); await new Promise(r=>setTimeout(r,225)); report('partial');
    resolvers[0]([rows[0]]); await task(); report('complete');
    view.destroy();
}
globalThis.nativeSupport=transcript;
