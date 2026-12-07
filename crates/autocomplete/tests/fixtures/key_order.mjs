import {EditorState, Prec} from '@codemirror/state';
import {EditorView, keymap, runScopeHandlers} from '@codemirror/view';
import {autocompletion, completionStatus, startCompletion, setSelectedCompletion} from '@codemirror/autocomplete';
const calls=[],output=[];
const view=new EditorView({parent:document.body,state:EditorState.create({extensions:[
  Prec.highest(keymap.of([{key:'Escape',run(){calls.push('before');return false}},
    {key:'Enter',run(v){v.dispatch({effects:setSelectedCompletion(1)});return false}}])),
  autocompletion({override:[()=>({from:0,filter:false,options:[{label:'a'},{label:'b'}]})]}),
  keymap.of([{key:'Escape',run(){calls.push('after');return true}}])
]})});view.focus();
function key(key,keyCode){return runScopeHandlers(view,new KeyboardEvent('keydown',{key,keyCode}),'editor')}
startCompletion(view);
for(let i=0;i<2;i++){if(!key('Escape',27)||completionStatus(view.state)!==null)throw Error('close');output.push(calls.splice(0).join(','))}
startCompletion(view);await new Promise(r=>setTimeout(r,200));if(!key('Enter',13))throw Error('accept');output.push(view.state.doc.toString());view.destroy();globalThis.nativeSupport=output;
