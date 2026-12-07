import {EditorView} from '@codemirror/view';
import {autocompletion,startCompletion,acceptCompletion,currentCompletions} from '@codemirror/autocomplete';
const events=[];let n=0;
const source=name=>ctx=>{events.push(`source ${name} ${ctx.explicit}`);return {from:ctx.pos,filter:false,options:[{label:name}]}};
const view=new EditorView({parent:document.body,extensions:[autocompletion({override:[source('a'),source('b')],interactionDelay:0,activateOnTyping:false,activateOnCompletion(c){events.push(`predicate ${++n} ${c.label}`);return n===2}})]});
const wait=n=>new Promise(r=>setTimeout(r,n));startCompletion(view);await wait(90);acceptCompletion(view);await wait(130);events.push(`rows ${currentCompletions(view.state).map(c=>c.label)}`);view.destroy();globalThis.nativeSupport=events;
