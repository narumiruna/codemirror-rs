// node lezer_private_publication.mjs <offline archive root> [--go]
import assert from 'node:assert/strict';
import {mkdtempSync,rmSync} from 'node:fs';
import {join,resolve} from 'node:path';
import {tmpdir} from 'node:os';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';
const dir=mkdtempSync(join(tmpdir(),'lezer-private-'));
try {
    const {load}=pinnedModules(resolve(process.argv[2]),dir,{offline:true});
    const {EditorState}=await load('@codemirror/state');
    const {Language,syntaxTree,syntaxTreeAvailable}=await load('@codemirror/language');
    const go=process.argv[3]==='--go';
    const language=go?(await load('@codemirror/lang-go')).goLanguage:(await load('@codemirror/lang-lezer')).lezerLanguage;
    Date.now=()=>0;
    const doc=go?'package main\n'+'func f() { println("😀") }\n'.repeat(385)+'var Tail = 0\n':
        '@top Main { Rule }\n'+'Rule { @digit+ }\n'.repeat(645)+'Tail { "x" }';
    const edit=doc.lastIndexOf('Tail');
    function sample(state){
        const tree=syntaxTree(state),ctx=state.field(Language.state).context;
        let h=2166136261,c=0;t(tree);
        function t(tree){tree.iterate({enter(n){c++;for(const x of [n.type.id,n.from,n.to])h=Math.imul(h^x,16777619);}});}
        return [ctx.treeLen,tree.length,c,h>>>0];
    }
    for(const strict of [false,true]) for(const mode of ['pending','handoff','staged','complete']){
        let stripped=0;
        const s=EditorState.create({doc,extensions:[language.configure({strict}),EditorState.transactionFilter.of(tr=>{
            if(tr.effects.some(e=>e.is(Language.setState))){stripped++;return {};}return tr;
        })]});
        const old=syntaxTree(s), f=s.field(Language.state), initial=sample(s),ctx=f.context;
        let rounds=0;
        let first=0;
        if(mode==='pending'||mode==='handoff'){
            if(mode==='handoff')ctx.work(()=>++first===720,doc.length);
            ctx.work(()=>{rounds++;return ctx.parse.parsedPos>=6111},doc.length);
        }
        else {ctx.work(Infinity,mode==='staged'?6520:doc.length);}
        assert.equal(syntaxTree(s),old);
        const available=syntaxTreeAvailable(s,mode==='complete'?doc.length:6520);
        const earlySelection=s.update({selection:{anchor:3}}).state;
        const beforeEdit={tree:sample(earlySelection),same:syntaxTree(earlySelection)===old};
        const changed=s.update({changes:{from:edit,to:edit+4,insert:'End'}}).state;
        const selected=s.update({selection:{anchor:7}}).state;
        const filtered=s.update({effects:Language.setState.of(new(f.constructor)(ctx))}).state;
        console.log(JSON.stringify({strict,mode,first,rounds,initial,available,beforeEdit,edit,changed:sample(changed),selected:sample(selected),filtered:sample(filtered),stripped,
            retained:syntaxTree(s)===old,adopted:syntaxTree(selected)===ctx.tree}));
    }
}finally{rmSync(dir,{recursive:true,force:true});}
