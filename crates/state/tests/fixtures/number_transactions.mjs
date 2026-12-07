// node crates/state/tests/fixtures/number_transactions.mjs target/cm-reference/archives
import assert from 'node:assert/strict';
import {mkdtempSync,rmSync} from 'node:fs';import {tmpdir} from 'node:os';import {join,resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';
const dir=mkdtempSync(join(tmpdir(),'number-tr-'));
try {
    const {load,pins}=pinnedModules(resolve(process.argv[2]),dir,{offline:true});const name='@codemirror/state';assert.equal(pins.get(name).version,'6.7.6');
    const {EditorState:S,EditorSelection:E,Facet,Compartment,StateField,StateEffect,Annotation}=await load(name);
    for (const mode of ['keep','protect','reject','replacement','bypass','checked start']) {
        const events=[],slot=new Compartment, note=Annotation.define(),pos=StateEffect.define({map:(p,c)=>c.mapPos(p,1)});
        const field=StateField.define({create:s=>s.selection.main.head,update:(old,tr)=>{events.push(['field',old,tr.newSelection.main.head]);return old+tr.newSelection.main.head;}});
        const probe=tr=>{const value=tr.state.field(field);assert.equal(tr.state.field(field),value);return [value,tr.state.doc.length,tr.newSelection.main.head,tr.effects.filter(e=>e.is(pos)).map(e=>e.value)];};
        const filter=S.transactionFilter.of(tr=>{events.push(['filter',...probe(tr)]);if(mode==='replacement')return [{changes:{from:.25,insert:'Q'},selection:{anchor:.75},effects:pos.of(1.75)}];return tr;});
        const ext=S.transactionExtender.of(tr=>{events.push(['extend',...probe(tr)]);return mode==='keep'?null:{annotations:note.of(7),effects:pos.of(.625)};});
        const start=S.create({doc:'abcd',selection:E.single(mode==='checked start'?1:.25),extensions:[slot.of(field),filter,ext,S.changeFilter.of(tr=>{events.push(['change',...probe(tr)]);return mode==='protect'?[.75,1.5]:mode!=='reject';})]});
        const tr=start.update({changes:{from:.5,to:1.75,insert:'Z'},effects:pos.of(2.25),filter:mode!=='bypass'}, {changes:{from:2,insert:'!'},effects:pos.of(3.125),selection:{anchor:1.25},sequential:mode==='keep'});
        const state=tr.state;console.log(JSON.stringify({mode,events,result:probe(tr),doc:state.sliceDoc(),changes:tr.changes.toJSON(),annotation:tr.annotation(note)??null,retained:start.field(field)}));
    }
}finally{rmSync(dir,{recursive:true,force:true})}
