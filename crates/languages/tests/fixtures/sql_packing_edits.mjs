// node sql_packing_edits.mjs target/cm-reference/archives > sql_packing_edits.json
import {mkdtempSync,rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join,resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';
const scratch=mkdtempSync(join(tmpdir(),'cm-sql-packing-'));
try {
    const {load}=pinnedModules(resolve(process.argv[2]),scratch,{offline:true});
    const {StandardSQL}=await load('@codemirror/lang-sql');
    const {TreeFragment}=await load('@lezer/common');
    const parser=StandardSQL.language.parser, pad='select 1; '.repeat(230);
    const rows=[];
    for(const n of [506,507,508,509,510,511]) {
        const doc=pad+'select ( '+'a '.repeat(n)+')'+' foo'.repeat(20)+';'+pad;
        const pos=doc.indexOf(';',pad.length)-2;
        const change={fromA:pos,toA:pos+1,fromB:pos,toB:pos+1};
        function group(t) {let g; t.iterate({enter(v){if(v.name==='Parens')g=[v.from,v.to,v.tree]}}); return g;}
        const old=parser.parse(doc), edited=parser.parse(doc.slice(0,pos)+'z'+doc.slice(pos+1),TreeFragment.applyChanges(TreeFragment.addTree(old),[change]));
        const back=parser.parse(doc,TreeFragment.applyChanges(TreeFragment.addTree(edited),[change]));
        const [lo,hi,t]=group(old),e=group(edited)[2];
        rows.push([n,pos,lo,hi,!!t,!!t && t===e,!!e && e===group(back)[2]]);
    }
    console.log(JSON.stringify(rows));
} finally {rmSync(scratch,{recursive:true,force:true})}
