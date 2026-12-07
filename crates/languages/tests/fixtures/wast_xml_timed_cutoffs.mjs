// TakeTree can report EOF after the crossing token even with stopAt(3000).
import {mkdtempSync,rmSync} from 'node:fs';
import {join,resolve} from 'node:path';
import {tmpdir} from 'node:os';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';
const dir=mkdtempSync(join(tmpdir(),'wast-xml-cutoff-'));
try {
    const {load}=pinnedModules(resolve(process.argv[2]),dir,{offline:true});
    const {EditorState}=await load('@codemirror/state');
    const {Language,syntaxTree,syntaxTreeAvailable}=await load('@codemirror/language');
    let now=0;
    for(const lang of ['wast','xml']) for(const ms of [0,20,21]){
        const pkg=await load('@codemirror/lang-'+lang), doc=(lang==='wast'?';;':'')+'x'.repeat(4200);
        Date.now=()=>now+=ms;
        const state=EditorState.create({doc,extensions:[pkg[lang+'Language']]});
        const sample=s=>[s.field(Language.state).context.treeLen,syntaxTree(s).length,syntaxTreeAvailable(s,doc.length)];
        const edited=state.update({changes:{from:3999,to:4000,insert:'X'}}).state;
        console.log(JSON.stringify({lang,ms,initial:sample(state),edited:sample(edited)}));
    }
}finally{rmSync(dir,{recursive:true,force:true})}
