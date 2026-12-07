// node wast_xml_timed_private.mjs <offline archive root>
import assert from 'node:assert/strict';
import {mkdtempSync,rmSync} from 'node:fs';
import {join,resolve} from 'node:path';
import {tmpdir} from 'node:os';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';
const dir=mkdtempSync(join(tmpdir(),'wast-xml-private-'));
try {
    const {load}=pinnedModules(resolve(process.argv[2]),dir,{offline:true});
    const {EditorState}=await load('@codemirror/state');
    const {Language,syntaxTree,syntaxTreeAvailable}=await load('@codemirror/language');
    let time=0, tick=0;
    Date.now=()=>time+=tick;
    function sample(state){
        const tree=syntaxTree(state),ctx=state.field(Language.state).context;
        let h=2166136261,c=0;t(tree);
        function t(tree){tree.iterate({enter(n){c++;for(const x of [n.type.id,n.from,n.to])h=Math.imul(h^x,16777619);}});}
        return [ctx.treeLen,tree.length,c,h>>>0];
    }
    const languages = process.argv[3] === '--rust' ? ['rust'] : ['wast','xml'];
    for(const lang of languages){
    const pkg=await load('@codemirror/lang-'+lang);
    const language=pkg[lang+'Language'];
    const unit=lang==='rust'?'fn f() { /*X\ud800😀*/ }\n':lang==='wast'?'(func $abc) ;;X\ud800😀\n':'<r a="X\ud800😀">n</r>\n';
    for (const ms of [0,1,21])
    for(const strict of [false,true]) for(const mode of ['pending','handoff','staged','complete']){
        const doc=(strict?unit.replace('\ud800😀','abc'):unit).repeat(645)+(lang==='wast'?'(func $Tail)':lang==='rust'?'fn Tail() {}':'<Tail/>');
        const edit=doc.lastIndexOf('Tail');
        tick=ms;
        let stripped=0;
        const s=EditorState.create({doc,extensions:[language.configure({strict}),EditorState.transactionFilter.of(tr=>{
            if(tr.effects.some(e=>e.is(Language.setState))){stripped++;return {};}return tr;
        })]});
        const old=syntaxTree(s), f=s.field(Language.state), initial=sample(s),ctx=f.context;
        tick=0;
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
        tick=ms;
        const changed=s.update({changes:{from:edit,to:edit+4,insert:'End'}}).state;
        const selected=s.update({selection:{anchor:7}}).state;
        const filtered=s.update({effects:Language.setState.of(new(f.constructor)(ctx))}).state;
        console.log(JSON.stringify({lang,ms,strict,mode,first,rounds,initial,available,beforeEdit,edit,changed:sample(changed),selected:sample(selected),filtered:sample(filtered),stripped,
            retained:syntaxTree(s)===old,adopted:syntaxTree(selected)===ctx.tree}));
    }
    }
}finally{rmSync(dir,{recursive:true,force:true});}
