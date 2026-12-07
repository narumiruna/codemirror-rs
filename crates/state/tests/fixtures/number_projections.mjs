// node crates/state/tests/fixtures/number_projections.mjs target/cm-reference/archives
import assert from 'node:assert/strict';import{mkdtempSync,rmSync}from'node:fs';import{tmpdir}from'node:os';import{join,resolve}from'node:path';import{pinnedModules}from'../../../parity-tests/tests/fixtures/pinned_modules.mjs';
const dir=mkdtempSync(join(tmpdir(),'number-projections-'));
try{const{pins,load}=pinnedModules(resolve(process.argv[2]),dir,{offline:true});const name='@codemirror/state';assert.equal(pins.get(name).version,'6.7.6');const {EditorState:S,EditorSelection:E,Facet,StateField:F,Compartment}=await load(name);
for(const initial of [0,.25]) for(const useMain of [false,true]) {
 const events=[], slot=new Compartment(), count=Facet.define({combine:x=>x[0]});
 const read=s=>useMain?s.selection.main.head:s.selection.ranges.length;
 const field=F.define({create:()=>-1,update:(_,tr)=>{events.push('update');return read(tr.state)}});
 const current=count.compute([field,'selection'],s=>{events.push('compute');return [s.field(field),s.selection.ranges.length,s.selection.mainIndex]});
 const replacement=slot.of([field,current]);const start=S.create({doc:'abcd',selection:E.single(initial),extensions:[S.allowMultipleSelections.of(true),replacement,S.transactionFilter.of(tr=>{events.push('filter');events.push(tr.state.facet(count));events.push(tr.state===tr.state);return {selection:E.single(1)};})]});events.length=0;
 let result;try{const t=start.update({changes:initial?{from:.25,to:.75,insert:'z'}:undefined,selection:E.create([E.cursor(.5),E.cursor(2)],2),effects:slot.reconfigure([current,field])});result=[t.state.facet(count),t.state.selection.main.head]}catch(e){result=e.name}
 console.log(JSON.stringify({initial,useMain,events,result,retained:[start.facet(count),start.selection.main.head]}));
}
const field=F.define({create:s=>Object.is(s.selection.main.head,-0),update:(_,t)=>Object.is(t.state.selection.main.head,-0)});
const origin=S.create({doc:'a',extensions:field}),proposal=origin.update({selection:E.single(-0)}).state,next=proposal.update({}).state;
console.log(JSON.stringify({sign:[origin,proposal,next,origin].map(s=>[s.field(field),Object.is(s.selection.main.head,-0),s.selection.main.head])}));
}finally{rmSync(dir,{recursive:true,force:true})}
