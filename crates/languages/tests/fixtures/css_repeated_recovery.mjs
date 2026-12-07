// This malformed sheet makes many recovery branches share a long LR prefix.
import {mkdtempSync,rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join,resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';
const root=mkdtempSync(join(tmpdir(),'css-repeated-'));
try {
    const {load}=pinnedModules(resolve(process.argv[2]),root,{offline:true});
    const {cssLanguage}=await load('@codemirror/lang-css');
    for(const count of [25,325,650]){
        const doc='[\n'+'{"a":1},\n'.repeat(count)+'0]';
        let hash=2166136261,depth=0,nodes=0,errors=0;
        cssLanguage.parser.parse(doc).iterate({enter(n){
            for(const value of [depth++,...Buffer.from(n.name),0,n.from,n.to]) hash=Math.imul(hash^value,16777619)>>>0;
            nodes++;errors+=n.type.isError;
        },leave(){depth--;}});
        console.log(JSON.stringify({count,nodes,errors,hash}));
    }
}finally{rmSync(root,{recursive:true,force:true});}
