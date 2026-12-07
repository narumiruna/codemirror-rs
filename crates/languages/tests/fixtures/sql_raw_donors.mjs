// node sql_raw_donors.mjs target/cm-reference/archives
import assert from 'node:assert/strict';
import {mkdtempSync,rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join,resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';
const dir=mkdtempSync(join(tmpdir(),'sql-donors-'));
try {
 const {load}=pinnedModules(resolve(process.argv[2]),dir,{offline:true});
 const {StandardSQL,MySQL}=await load('@codemirror/lang-sql');
 const {TreeFragment,NodeProp}=await load('@lezer/common');
 const {ContextTracker,ExternalTokenizer}=await load('@lezer/lr');
 const std=StandardSQL.language.parser, mysql=MySQL.language.parser;
 const prop=new NodeProp();
 const marked=std.configure({props:[prop.add({Identifier:42})]});
 const group='select (div '+'x '.repeat(3600)+');';
 const src=group+' '+group, split=group.length+1;
 const a=marked.parse(src), b=mysql.parse(src);
 const mix=[new TreeFragment(0,split,a,0,false,true),new TreeFragment(split,src.length,b,0,true,false)];
 // Use whole groups well inside each cut. Inspect both lexical decisions and row identities.
 const points=[0,8,22,split,split+8,split+22,split+3022];
 function sample(tree,parents) {return points.map(at=>{
  const n=tree.resolveInner(at,1), id=n=>n.tree||n.context.buffer;
  return [n.name,n.from,n.to,n.type.prop(prop)??0,...parents.map(p=>id(n)===id(p.resolveInner(at,1)))];
 });}
 const wraps=[];
 const wrapped=mysql.configure({wrap(inner,input,fr){wraps.push(fr.map(f=>[f.from,f.to,f.offset,f.openStart,f.openEnd]));return inner}});
 const first=wrapped.parse(src,mix), second=std.parse(src,TreeFragment.addTree(first));
 const at=2884, bad=src.slice(0,at)+']'+src.slice(at);
 const gaps=TreeFragment.applyChanges(TreeFragment.addTree(a),[{fromA:at,toA:at,fromB:at,toB:at+1}]);
 let strict;try{mysql.configure({strict:true}).parse(bad,gaps)}catch(e){strict=Number(/No parse at (\d+)/.exec(String(e))[1])}
 const repair=mysql.parse(bad,gaps);
 let repairHash=2166136261;repair.iterate({enter(n){for(const v of [n.type.id,n.from,n.to])repairHash=Math.imul(repairHash^v,16777619)>>>0;}});
 const from=std.tokenizers.find(t=>t instanceof ExternalTokenizer);
 const reuse=[];
 const tracker=new ContextTracker({start:0,strict:false,reuse:(cx,node,stack)=>{reuse.push([node.type.id,stack.pos]);return 1}});
 // The scanner must not run inside an accepted fragment. It observes the reuse context on the new word.
 const scanner=new ExternalTokenizer((input,stack)=>{if(input.next===64){input.advance();input.acceptToken(stack.context?21:18)}else from.token(input,stack)}, {contextual:true});
 const hooked=std.configure({contextTracker:tracker,tokenizers:[{from,to:scanner}]});
 const edit=src.slice(0,at)+'@ '+src.slice(at), mapped=TreeFragment.applyChanges(TreeFragment.addTree(a),[{fromA:at,toA:at,fromB:at,toB:at+2}]);
 const h=hooked.parse(edit,mapped);
 assert(reuse.length>0); assert.equal(h.resolveInner(at,1).type.id,21);
 const plain='select ('+'x '.repeat(3600)+');', saved=std.parse(plain);
 const broken=plain.slice(0,at)+']'+plain.slice(at);
 const selected=TreeFragment.applyChanges(TreeFragment.addTree(saved),[{fromA:at,toA:at,fromB:at,toB:at+1}]);
 const warm=std.parse(broken,selected), ids=new Map(), repairShared=[];
 let i=0;
 saved.iterate({enter(n){const node=n.node, obj=node.tree||node.context.buffer;
  if(!ids.has(obj))ids.set(obj,new Map());ids.get(obj).set(node.tree?-1:node.index,i++);}});
 i=0;warm.iterate({enter(n){const node=n.node,j=ids.get(node.tree||node.context.buffer)?.get(node.tree?-1:node.index),last=repairShared.at(-1);
 if(j!==undefined){if(last && last[0]+last[2]===j && last[1]+last[2]===i)last[2]++;else repairShared.push([j,i,1]);}i++;}});
 // A complete recovered Tree can also be selected by a strict raw parser.
 const strictParser=mysql.configure({strict:true});
 let strictRepair;
 try {const again=strictParser.parse(bad,TreeFragment.addTree(repair));
  strictRepair={name:again.resolveInner(8,1).name, errors:0};
  again.iterate({enter(n){if(n.type.isError)strictRepair.errors++}});
 } catch(e) {strictRepair={at:Number(/No parse at (\d+)/.exec(String(e))[1])};}
 // A stock donor has no stored context hash (zero). A strict recipient
 // compares its current hash before reuse, independently of the tokenizer.
 const missing='select (div '+'x '.repeat(3600);
 const incomplete=std.parse(missing);
 let strictMissing;
 try { const t=strictParser.parse(missing,TreeFragment.addTree(incomplete));
  strictMissing=[t.resolveInner(8,1).name,t.toString()===incomplete.toString()];
 } catch(e){strictMissing=[Number(/No parse at (\d+)/.exec(String(e))[1])];}
 // A raw tree from another grammar is not a compatible SQL publication.
 const {parser:jsonParser}=await load('@lezer/json');
 const unrelated=jsonParser.parse('['+'1,'.repeat(7212)+'1]');
 const foreign=mysql.parse(src,TreeFragment.addTree(unrelated)).resolveInner(8,1);
 assert.equal(foreign.name,'Keyword');
 const stopped=mysql.configure({wrap(inner){inner.stopAt(22);return inner}}).parse(src,mix);
 const stopRow=stopped.resolveInner(8,1);
 const stop=[stopped.length,stopRow.name,stopRow.type.prop(prop)??0,stopRow.context.buffer===a.resolveInner(8,1).context.buffer];
 const resumed=mysql.parse(src,TreeFragment.addTree(stopped)), resumedNode=resumed.resolveInner(8,1);
 const stopDonates=[resumedNode.name,resumedNode.type.prop(prop)??0,resumedNode.context.buffer===stopRow.context.buffer];
 const small=[];
 for (const text of ['a','select x;','select (a)','select (','select x; select y;','x /*foo*/ .y','x'+' '.repeat(150)+'.y;',';;','('+'x '.repeat(400)+')']) {
   const donor=std.parse(text), recipient=std.configure({bufferLength:0});
   const observed=recipient.parse(text,TreeFragment.addTree(donor));
   const old=new Set();donor.iterate({enter(n){if(n.node.tree)old.add(n.node.tree);else old.add(n.node.context.buffer)}});
   let copies=0;observed.iterate({enter(n){if(old.has(n.node.tree||n.node.context.buffer))copies++}});
   small.push([text.length,copies]);
 }
 const repeatMarker=new NodeProp();
 const otherRows=marked.configure({props:[repeatMarker.add(t=>t.id===33?1:undefined)]});
 const r0=otherRows.parse(src), r1=mysql.parse(src,TreeFragment.addTree(r0));
 const shift=TreeFragment.applyChanges(TreeFragment.addTree(r1),[{fromA:at,toA:at,fromB:at,toB:at+2}]);
 const r2=mysql.parse(edit,shift), r3=otherRows.parse(edit,shift);
 const nestedRows=[r1,r2,r3].map(t=>{const n=t.resolveInner(8,1);return [n.name,n.type.prop(prop)??0,n.context.buffer===r0.resolveInner(8,1).context.buffer]});
 const manual=[];
 for(const [openStart,openEnd] of [[false,false],[true,false],[false,true]]) {
    const f=new TreeFragment(8,43,a,0,openStart,openEnd);
    const t=mysql.parse(src,[f]), n=t.resolveInner(8,1);
    manual.push([openStart,openEnd,n.name,n.type.prop(prop)??0,n.context.buffer===a.resolveInner(8,1).context.buffer]);
 }
 const strictCxs=[0,9].map(hash=>{
  const tracker=new ContextTracker({start:hash,hash:cx=>cx});
  const p=mysql.configure({contextTracker:tracker});
  const result=p.parse(src,TreeFragment.addTree(a)), n=result.resolveInner(8,1);
  return [hash,n.name,n.type.prop(prop)??0];
 });
 // All stock dialects share these goto tables. Only these terms can be
 // shifted as a Tree; a standalone token is not necessarily reusable.
 const gotos=std.nodeSet.types.filter(t=>Array.from({length:std.states.length/6},(_,s)=>std.getGoto(s,t.id)).some(n=>n>=0)).map(t=>t.id);
 const context=(base,start)=>base.configure({contextTracker:new ContextTracker({
  start,hash:x=>x,shift:(cx,t)=>t===20?5:cx,reuse:()=>7})});
 const dynamic=context(marked,4).parse(src);
 const hashSamples=(t,prev)=>points.map(at=>{const n=t.resolveInner(at,1), p=prev.resolveInner(at,1);
  return [n.name,n.type.prop(prop)??0,(n.tree||n.context.buffer)===(p.tree||p.context.buffer)];});
 const dynamicCxs=[];
 for(const [start,p] of [[null,mysql],[4,context(mysql,4)],[9,context(mysql,9)]]) {
  const d=p.parse(src,TreeFragment.addTree(dynamic));
  const again=context(std,9).parse(src,TreeFragment.addTree(d));
  dynamicCxs.push([start,hashSamples(d,dynamic),hashSamples(again,d)]);
 }
 assert.deepEqual(gotos,[26,27,28,29,30,31,32,33,34]);
 assert(small.every(([,copies])=>copies===0));
 console.log(JSON.stringify({stopDonates,stop,foreign:foreign.name,nestedRows,small,manual,strictMissing,gotos,dynamicCxs,strictRepair,strictCxs,repairShared,points,wraps,first:sample(first,[a,b]),second:sample(second,[a,b,first]),strict,repairHash,reuse,hookTerm:h.resolveInner(at,1).type.id}));
} finally {rmSync(dir,{recursive:true,force:true})}
