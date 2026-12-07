// Observe the real Language worker's queue across parser replacement. Deliver
// only requested callbacks; an idle, covered replacement must not run at all.
import assert from 'node:assert/strict';
import {mkdtempSync,rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join,resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';
const root = mkdtempSync(join(tmpdir(),'style-switch-'));
const {setTimeout:schedule,clearTimeout:cancel}=globalThis;
try {
    const {load}=pinnedModules(resolve(process.argv[2]),root,{offline:true});
    const {EditorState,Compartment}=await load('@codemirror/state');
    const {syntaxParserRunning, syntaxTreeAvailable}=await load('@codemirror/language');
    const {css}=await load('@codemirror/lang-css'), {json}=await load('@codemirror/lang-json');
    const {rust}=await load('@codemirror/lang-rust'), {java}=await load('@codemirror/lang-java');
    Date.now=()=>1000;
    for(const [source,a,b] of [['css',css,json],['json',json,css],['rust',rust,java]]) for(const pending of [false,true]) for(const end of [80,4200]) {
        const text=source==='rust'?'// shared comment\n'.repeat(350):'[\n'+('"'+'a'.repeat(160)+'",\n').repeat(38)+'0]';
        let wake=null,worker=null;
        globalThis.setTimeout=fn=>{wake=fn; return 1;}; globalThis.clearTimeout=()=>{wake=null;};
        const slot=new Compartment();
        const view={state:EditorState.create({doc:text, extensions:slot.of(a())}),viewport:{from:0,to:end},hasFocus:false,
            plugin(p){return worker??=p.create(this)}, dispatch(spec){const tr=this.state.update(spec); this.state=tr.state; worker.update({view:this,docChanged:tr.docChanged,selectionSet:!!tr.selection});}};
        assert(syntaxParserRunning(view));
        const drain=()=>{for(let i=0;worker.isWorking()&&i<8;i++)wake(); assert(!worker.isWorking());};
        if(!pending){drain();assert(syntaxTreeAvailable(view.state,text.length));}
        view.dispatch({effects:slot.reconfigure(b())});const queued=worker.isWorking();
        drain();view.dispatch({effects:slot.reconfigure(a())});const back=worker.isWorking();
        worker.destroy();view.state=view.state.update({effects:slot.reconfigure([])}).state;
        view.state=view.state.update({effects:slot.reconfigure(b())}).state;worker=null;
        const fresh=syntaxParserRunning(view);worker.destroy();
        console.log(JSON.stringify({source,pending,end,queued,back,fresh}));
    }
}finally{globalThis.setTimeout=schedule;globalThis.clearTimeout=cancel;rmSync(root,{recursive:true,force:true});}
