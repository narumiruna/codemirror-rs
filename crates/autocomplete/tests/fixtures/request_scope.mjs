// Loaded by capture_browser_fixture.mjs in Chromium, not a mock view.
import {EditorState,EditorSelection} from '@codemirror/state';
import {EditorView} from '@codemirror/view';
import {autocompletion,startCompletion,currentCompletions} from '@codemirror/autocomplete';
const events=[],wait=n=>new Promise(r=>setTimeout(r,n));let pending,old;
const language=ctx=>{events.push('language');return null};
const deferred=ctx=>{events.push(`start ${ctx.pos} ${ctx.explicit}`);old=ctx;
 ctx.addEventListener('abort',()=>events.push(`first ${ctx.aborted}`));
 ctx.addEventListener('abort',()=>events.push(`second ${ctx.aborted}`),{onDocChange:true});
 return new Promise(r=>pending=r)};
const view=new EditorView({parent:document.body,state:EditorState.create({doc:'🦀xyz',selection:EditorSelection.range(2,5),extensions:[EditorState.languageData.of(()=>[{autocomplete:language}]),autocompletion({override:[deferred],activateOnTyping:false})]})});
startCompletion(view);await wait(90);
view.dispatch({changes:{from:2,to:5,insert:'a'},selection:{anchor:3},userEvent:'input.type'});
events.push(`aborted ${old.aborted}`);old.addEventListener('abort',()=>events.push('late'));
pending({from:2,options:[{label:'apple'}]});await wait(5);events.push(`rows ${currentCompletions(view.state).length}`);
view.destroy();globalThis.nativeSupport=events;
