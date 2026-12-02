// node crates/parity-tests/tests/fixtures/utf16_language_data.mjs <archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length,3,'provide pinned archives');
const root=mkdtempSync(join(tmpdir(),'utf16-language-data.'));
try {
    const {load,pins}=pinnedModules(resolve(process.argv[2]),root);
    assert.equal(pins.get('@codemirror/state').version,'6.7.6');
    const {CharCategory, Compartment, EditorSelection, EditorState, Prec, StateEffect, StateField, Text}=await load('@codemirror/state');
    const unitKey='\ud800';
    const lines=['a😀-b#c', '.\ud800x'];
    const units=s=>Array.from({length:s.length},(_,i)=>s.charCodeAt(i));
    const probes=[0,2,3,4,6,7,8,10,11];
    const clusters=['-','.','#','\ud800','\ud83d','\ude00','😀','X',' ','\t\u00a0'];
    let calls=[];
    const source=(id, make)=>EditorState.languageData.of((state, at, side)=>{
        calls.push([id,at,side,state.doc.length,state.selection.main.head]);
        return make(state,at,side);
    });
    const primary=id=>Prec.high(source(id,(state,at,side)=>{
        if (at>8 || at===8 && side>0) return [];
        return [{name:`${id}:${state.doc.length}:${side}`,wordChars:at===2?'':id==='initial'?'-\ud800':'.\ud83d', [unitKey]:id+'\udfff'},
            {name:`${id}:second`,wordChars:'*'}];
    }));
    const fallback=source('fallback',(_state,at)=>[{name:`fallback:${at}`,wordChars:'#'}, {name:'tail', [unitKey]:'\ud83d'}]);
    const appended=Prec.low(source('appended',()=>[{name:'appended', wordChars:'?', [unitKey]:'\udccc'}]));
    const slot=new Compartment();
    const observer=StateField.define({create(){return null},update(_,tr){
        return [tr.startState.languageDataAt('name',2),tr.state.languageDataAt('name',2)];
    }});
    function report(phase,state,observed=null,updateCalls=[]) {
        calls=[];
        const queries=probes.map(at=>{
            const sides=[-1,1].map(side=>[state.languageDataAt('name',at,side),state.languageDataAt(unitKey,at,side).map(units)]);
            const category=state.charCategorizer(at);
            const word=state.wordAt(at);
            return {at,sides,categories:clusters.map(cluster=>CharCategory[category(cluster)]),word:word&&[word.from,word.to]};
        });
        console.log(JSON.stringify({phase,queries,calls,observed,updateCalls}));
    }
    const before=EditorState.create({doc:Text.of(lines),selection:EditorSelection.single(2),extensions:[fallback, observer, slot.of(primary('initial'))]});
    report('initial',before);
    calls=[];
    const after=before.update({changes:{from:10,to:10,insert:'z'},selection:EditorSelection.single(3),
        effects:[slot.reconfigure(primary('changed')),StateEffect.appendConfig.of(appended)]}).state;
    const during=calls;
    report('changed',after,after.field(observer),during);
    report('retained',before);
    calls=[];
    const removed=after.update({effects:slot.reconfigure([])}).state;
    const removedCalls=calls;
    report('removed',removed,removed.field(observer),removedCalls);
} finally {
    rmSync(root,{recursive:true,force:true});
}
