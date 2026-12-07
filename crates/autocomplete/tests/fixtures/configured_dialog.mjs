// Compare state reconfiguration, not only the values in the config object.
import {EditorState,Compartment} from '@codemirror/state';
import {EditorView} from '@codemirror/view';
import {autocompletion,startCompletion,closeCompletion,currentCompletions,selectedCompletionIndex,completionStatus} from '@codemirror/autocomplete';
const out=[],settings=new Compartment(),over=new Compartment();
const options=['apOne','apTwo','alpha'].map(label=>({label}));
const source=ctx=>({from:0,options});
const view=new EditorView({parent:document.body,state:EditorState.create({doc:'ap',selection:{anchor:2},extensions:[EditorState.languageData.of(()=>[{autocomplete:source}]),autocompletion({filterStrict:false,compareCompletions:(a,b)=>b.label.localeCompare(a.label)}),settings.of(autocompletion({filterStrict:true,selectOnOpen:false})),over.of([])]})});
async function open(){startCompletion(view);await new Promise(r=>setTimeout(r,90));const s=view.state;out.push(`${completionStatus(s)??'-'} ${selectedCompletionIndex(s)??'-'} [${currentCompletions(s).map(c=>c.label)}]`);closeCompletion(view)}
await open();view.dispatch({effects:settings.reconfigure([])});await open();view.dispatch({effects:over.reconfigure(autocompletion({override:[]}))});await open();view.dispatch({effects:over.reconfigure([])});await open();view.destroy();globalThis.nativeSupport=out;
