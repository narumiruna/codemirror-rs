// node sql_repair_sweep.mjs <offline archive directory>
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';
const dir=mkdtempSync(join(tmpdir(),'sql-repair-sweep-'));
try {
    const {load}=pinnedModules(resolve(process.argv[2]),dir,{offline:true});
    const {StandardSQL}=await load('@codemirror/lang-sql');
    const terms=['a','select',' ','.',';',')','(','[',']','{','}', '_',' ', '/*x*/',','];
    const hash=(h,v)=>Math.imul(h^v,16777619)>>>0;
    function tree(doc){let d=0,named=2166136261,packed=named;
        StandardSQL.language.parser.parse(doc).iterate({enter(n){for(const v of [d++,n.type.id,n.from,n.to])named=hash(named,v);packed=hash(packed,+!n.node.tree);},leave(){d--;}});
        return [named,packed];}
    const controls=['{];];)','{)_))(([)};',',];(}[;)}}]'].map(doc=>[doc,tree(doc)]);
    let seed=42;
    const chunks=[];
    for(let batch=0;batch<36;batch++){
        let named=2166136261,packed=named;
        for(let i=500*batch;i<500*(batch+1);i++){
            let doc='';for(let j=0;j<i%48+1;j++){
                seed=(Math.imul(seed,1664525)+1013904223)>>>0;doc+=terms[(seed>>>7)%terms.length];
            }
            const [n,p]=tree(doc);named=hash(named,n);packed=hash(packed,p);
        }
        chunks.push([named,packed]);
    }
    console.log(JSON.stringify({terms,controls,chunks}));
} finally {rmSync(dir,{recursive:true,force:true});}
