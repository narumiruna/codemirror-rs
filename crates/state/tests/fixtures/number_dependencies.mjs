// node crates/state/tests/fixtures/number_dependencies.mjs target/cm-reference/archives
import {mkdtempSync,rmSync} from 'node:fs';import {tmpdir} from 'node:os';import {join,resolve} from 'node:path';import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';
const dir=mkdtempSync(join(tmpdir(),'number-dependencies-'));
try{const {load}=pinnedModules(resolve(process.argv[2]),dir,{offline:true});const {EditorState,EditorSelection,StateField,Facet,Compartment}=await load('@codemirror/state');
 const log=[];const slot=new Compartment(),f=StateField.define({create:s=>s.selection.main.head,update:(_,tr)=>tr.state.selection.main.head});
 const inputs=Facet.define(),scalar=Facet.define({combine:xs=>xs[0]??0}),watch=Facet.define();const term=inputs.from(f,x=>{log.push('project');return x+1});
 const select=scalar.compute(['selection'],s=>{log.push('select');return Math.floor(s.selection.main.head)});const dep=watch.compute([scalar],s=>{log.push('watch');return s.facet(scalar)});
 let s=EditorState.create({doc:'abc',selection:EditorSelection.single(.25),extensions:[slot.of([term,select]),dep,f]}),before=null;
 for(const step of ['start','empty','same','same floor','new floor','replace equal','restore']){if(step!=='start')s=s.update(step==='empty'?{}:step==='replace equal'?{effects:slot.reconfigure([inputs.of(2.5),scalar.of(1)])}:step==='restore'?{effects:slot.reconfigure([term,select])}:{selection:{anchor:step==='same'?.25:step==='same floor'?.75:1.5}}).state;
 const v=s.facet(inputs),w=s.facet(watch);console.log(JSON.stringify({step,field:s.field(f),inputs:v,watch:w,same:before&&[before[0]===v,before[1]===w],log:log.splice(0).sort()}));before=[v,w];}
}finally{rmSync(dir,{recursive:true,force:true})}
