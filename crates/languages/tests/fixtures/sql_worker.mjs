// node sql_worker.mjs <offline archive directory>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';
const dir=mkdtempSync(join(tmpdir(),'sql-worker-'));
try {
    const {load}=pinnedModules(resolve(process.argv[2]),dir,{offline:true});
    const {sql,StandardSQL}=await load('@codemirror/lang-sql');
    const {EditorState}=await load('@codemirror/state');
    const {Language,syntaxTree,syntaxParserRunning}=await load('@codemirror/language');
    Date.now=()=>1000;
    const parser=StandardSQL.language.parser;
    function shape(tree) {
        let count=0, hash=2166136261, packed=2166136261, depth=0;
        tree.iterate({enter(n){
            for(const word of [depth++,n.type.id,n.from,n.to])hash=Math.imul(hash^word,16777619);
            packed=Math.imul(packed ^ Number(!n.node.tree),16777619);count++;
        },leave(){depth--;}});
        return [tree.length,count,hash>>>0,packed>>>0];
    }
    const rows=[];
    for(const [prefix,part,repeat,tail] of [
        ['','select 1;\n',510,''],['select (','x ',2700,');'],
        ['select ','/*😀*/ (x; 2);\n',210,'tail'],['select ','x ',5,"'abcdefgh'"],
    ]) {
        const doc=prefix+part.repeat(repeat)+tail;
        const cuts=[...new Set([0, 1, 7, 22,3000,3400,doc.length].filter(v=>v<=doc.length))];
        const stops=cuts.map(cut=>{let p=parser.startParse(doc);if(cut<doc.length)p.stopAt(cut);let t;while(!(t=p.advance())){}return [cut,shape(t)];});
        const state=EditorState.create({doc,extensions:sql()});
        const installed=[state.field(Language.state).context.treeLen,shape(syntaxTree(state))];
        assert.equal(installed[0],Math.min(doc.length,3000));
        const wakes=[];
        if(doc.length>=5000){
            const timers = new Map(); let id=0;
            globalThis.setTimeout=fn=>{timers.set(++id,fn);return id};
            globalThis.clearTimeout=key=>timers.delete(key);
            const view={state,hasFocus:true,viewport:{from:0,to:3400},
                plugin(def){return this.worker??=def.create(this)},
                dispatch(spec){const tr=this.state.update(spec);this.state=tr.state;
                    this.worker.update({view:this,docChanged:tr.docChanged,selectionSet:!!tr.selection})}};
            const snap=s=>[s.field(Language.state).context.treeLen,shape(syntaxTree(s))];
            function wake(){assert.equal(timers.size,1);const [[key,fn]]=timers;timers.delete(key);fn();wakes.push(snap(view.state));}
            assert(syntaxParserRunning(view));view.worker.update({view,docChanged:false,selectionSet:false});
            wakes.push(snap(state.update({changes:{from:doc.length,insert:' '}}).state));
            wake();wake();
            view.dispatch({changes:{from:doc.length,insert:' '}});assert(!syntaxParserRunning(view));wakes.push(snap(view.state));
            view.worker.destroy();
        }
        rows.push({prefix,part,repeat,tail,stops,installed,wakes});
    }
    console.log(JSON.stringify(rows));
} finally {rmSync(dir,{recursive:true,force:true});}
