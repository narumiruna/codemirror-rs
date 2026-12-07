import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';
const dir=mkdtempSync(join(tmpdir(),'state-word-'));
try {
    const {load}=pinnedModules(resolve(process.argv[2]),dir,{offline:true});
    const {EditorState}=await load('@codemirror/state');
    for(const p of [-1,0,.25,1.25,2.75,3,4.5,5.5,7,8.25,9.5,11,12,15,20]) {
        const events=[];
        const state=EditorState.create({doc:'ab-c\nq😀e\u0301 !!',extensions:EditorState.languageData.of((s,pos,side)=>{
            events.push([pos,side]);return [{wordChars:'-'}];
        })});
        let result;
        try {const r=state.wordAt(p);result=r?[r.anchor,r.head]:null;}catch(e){result=e.name;}
        console.log(JSON.stringify({p,result,events}));
    }
} finally {rmSync(dir,{recursive:true,force:true});}
