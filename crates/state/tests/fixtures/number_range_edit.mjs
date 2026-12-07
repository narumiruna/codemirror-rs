import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join,resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';
const dir=mkdtempSync(join(tmpdir(),'state-number-edit-'));
try {
    const {load}=pinnedModules(resolve(process.argv[2]),dir,{offline:true});
    const {EditorState,EditorSelection,StateEffect}=await load('@codemirror/state');
    for(const op of ['replace','range','callback error','negative zero','negative start']) {
        const events=[],effect=StateEffect.define({map(p,c){events.push(['map',p,c.toJSON()]);return c.mapPos(p,-1)}});
        const signed=n=>Object.is(n,-0)?'-0':n;
        const first=op==='negative zero'?-0:op==='negative start'?-.5:.25;
        const state=EditorState.create({doc:'abcd|xyz',extensions:[EditorState.allowMultipleSelections.of(true),EditorState.lineSeparator.of('|'),EditorState.changeFilter.of(tr=>{events.push(['hook',tr.changes.toJSON(),signed(tr.newSelection.main.head)]);return true})],selection:EditorSelection.create([EditorSelection.cursor(first),EditorSelection.range(3.5,2.5),EditorSelection.cursor(6.75)],1)});
        let result;
        try {const plan=op==='replace'?state.replaceSelection('A|Z'):state.changeByRange(r=>{
            events.push(['visit',signed(r.anchor),signed(r.head)]);if(op==='callback error'&&r.from>2)throw new RangeError('stop');
            return {changes:{from:r.from,to:r.to,insert:'!'},range:EditorSelection.cursor(r.from+.5,1),effects:effect.of(r.from+.25)};
        });
        const next=state.update(plan).state;
        result={changes:plan.changes.toJSON(),selection:next.selection.toJSON(),doc:next.doc.toJSON(),length:next.doc.length,effects:plan.effects.map(e=>e.value)};
        }catch(e){result=e.name;}
        console.log(JSON.stringify({op,events,result}));
    }
}finally{rmSync(dir,{recursive:true,force:true});}
