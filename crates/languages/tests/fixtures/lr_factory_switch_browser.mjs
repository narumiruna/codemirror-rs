// Mounted control for lr_factory_switch.mjs. Use the real clock and idle queue.
import {EditorState, Compartment} from '@codemirror/state';
import {EditorView} from '@codemirror/view';
import {Language, syntaxTree, syntaxTreeAvailable, syntaxParserRunning} from '@codemirror/language';
import {rust} from '@codemirror/lang-rust';
import {json} from '@codemirror/lang-json';

const first='fn f() {} // \ud800😀\n'.repeat(360);
const second='[\n'+'{"k":"\ud800😀"},\n'.repeat(370)+'null]';
const slot=new Compartment(), events=new Set();
const view=new EditorView({parent:document.body,state:EditorState.create({doc:first,extensions:[
    slot.of(rust()),EditorView.theme({'&':{height:'125px'},'.cm-scroller':{overflow:'auto'}}),
    EditorView.updateListener.of(u=>{if(u.transactions.some(tr=>tr.effects.some(e=>e.is(Language.setState))))events.add(syntaxTree(u.state));}),
]})});
async function published() {
    const until=performance.now()+8000;
    while(!syntaxTreeAvailable(view.state,view.state.doc.length)||syntaxParserRunning(view)) {
        if(performance.now()>until)throw new Error('no idle publication');
        await new Promise(r=>setTimeout(r,12));
    }
    const tree=syntaxTree(view.state);
    if(!events.has(tree)||tree.length!==view.state.doc.length)throw new Error('no public worker dispatch');
    let n=0,h=2166136261;
    tree.iterate({enter(v){
        for(const x of [v.type.id,v.from,v.to])h=Math.imul(h^x,16777619);
        n++;
    }});
    return [tree.type.name,tree.length,n,h>>>0].join('\t');
}
try {
    if(view.viewport.to>=first.length) throw new Error('unmeasured viewport');
    const rows=[await published()];
    const old=view.state, retained=syntaxTree(old);
    view.dispatch({effects:slot.reconfigure(json()),changes:{from:0,to:first.length,insert:second},selection:{anchor:second.length},scrollIntoView:true});
    rows.push(await published());
    if(syntaxTree(old)!==retained || syntaxTree(view.state)===retained || view.viewport.to!==second.length) throw new Error('wrong retained tree or scroll target');
    globalThis.nativeSupport=rows;
}finally{view.destroy();}
