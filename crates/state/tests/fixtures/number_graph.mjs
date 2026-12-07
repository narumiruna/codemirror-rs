// node crates/state/tests/fixtures/number_graph.mjs target/cm-reference/archives
import assert from 'node:assert/strict';
import {mkdtempSync,rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join,resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';
const dir=mkdtempSync(join(tmpdir(),'number-graph-'));
try {
    const {load,pins}=pinnedModules(resolve(process.argv[2]),dir,{offline:true});
    const name='@codemirror/state'; assert.equal(pins.get(name).version,'6.7.6');
    const {EditorState:S,EditorSelection:E,StateField:F,Facet,Compartment,Prec,StateEffect,Annotation,combineConfig}=await load(name);
    const sum=Facet.define({combine:xs=>xs.reduce((a,b)=>a+b,0)}), slot=new Compartment(), mark=Annotation.define();
    const head=F.define({create:s=>s.selection.main.head,update:(_,tr)=>tr.state.selection.main.head,provide:f=>sum.from(f,x=>x+1)});
    const derived=F.define({create:s=>s.facet(sum), update:(old,tr)=>old+tr.state.facet(sum)+(tr.annotation(mark)??0),toJSON:(v,s)=>v+s.selection.main.head,fromJSON:(v,s)=>v-s.selection.main.head});
    const data=(s,p,side)=>[{value:[p,side,s.field(derived)]}];
    const config=[derived,slot.of([sum.of(2),head]),S.languageData.of(data),Prec.high(S.languageData.of((s,p)=>[{value:p}]))];
    const read=s=>[s.selection.main.head,s.doc.length,s.field(head,false)??null,s.field(derived),s.facet(sum),s.languageDataAt('value',-.25,.75)];
    let s=S.create({doc:'ab',selection:E.single(.25),extensions:config}), initial=s;
    const states=[read(s)];
    const steps=[{changes:{from:.25,to:.75,insert:'Z'},annotations:mark.of(3)}, {},{effects:slot.reconfigure(sum.of(4))},{selection:E.single(.625),effects:slot.reconfigure([head,sum.of(5)])}];
    for(const spec of steps){s=s.update(spec).state;states.push(read(s))}
    const saved=s.toJSON({derived});const restored=S.fromJSON(saved,{extensions:config},{derived});
    const error=f=>{try{f();return null}catch(e){return e.name}};
    let cycle;cycle=F.define({create:s=>s.field(cycle),update:x=>x});
    console.log(JSON.stringify({states,retained:read(initial),saved,restored:read(restored),invalid:error(()=>s.update({selection:E.single(99)})),cycle:error(()=>S.create({extensions:[cycle]})),duplicate:error(()=>s.update({effects:StateEffect.appendConfig.of(slot.of([]))}).state)}));
    const fx=(n,method,a,b)=>{const rules=Object.assign(Object(n),{x:Object(n)[method]});try{return combineConfig([{x:a},{x:b}],{},rules).x}catch(e){return e.name}};
    for(const [method,values,arguments_] of [['toFixed',[2.5,1.25,2.55,-2.5,1.005,-0,1e21,4.5],[-1,0,1,2,100,101]],['toString',[.5,1/3,-13.25,Number.MIN_VALUE,5e19,Number.MAX_VALUE],[2,3,5,16,36]], ...['toPrecision','toExponential'].map(method=>[method,[0,2.5,-1.25,1/3,1250,1e-7,1e23,Number.MIN_VALUE,Infinity],[-1,0,1,2,3,21,100,101]]),...['slice','substring','substr'].map(method=>[method,['a😀\ud800'],[-5,-2,.5,1,2,9]])]){
        const units=s=>Array.from({length:s.length},(_,i)=>s.charCodeAt(i));
        for(const value of values) for(const a of arguments_){const string=typeof value==='string';const result=fx(value,method,a,string?3:null);console.log(JSON.stringify({method,value:string?units(value):String(value),a,result:string?units(result):result}));}
    }
}finally{rmSync(dir,{recursive:true,force:true})}
