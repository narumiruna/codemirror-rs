// node lezer_recovery_matrix.mjs <offline archive directory>
import {mkdtempSync, rmSync} from 'node:fs';
import {join, resolve} from 'node:path';
import {tmpdir} from 'node:os';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';
const dir = mkdtempSync(join(tmpdir(),'cm-lezer-recovery-'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), dir, {offline:true});
    const {lezerLanguage} = await load('@codemirror/lang-lezer');
    const parser = lezerLanguage.parser, strict = parser.configure({strict:true});
    const rules=['R { x y }','@top T { x | y }','@precedence { x @left, y }',
        '@tokens { x { @digit+ } }','@skip { space }','@external tokens t from "src" { tok }',
        'R<a,b> { (a b?) }','@local tokens { @else Word }'];
    const inserts=['', '{','}', '[@name=x]', '@specialize', '"', 'x', ',', '/*', '\n', '\udc00', '😀'];
    let seed=0x2468ace1;
    const pick=n=>((seed=(Math.imul(seed,1664525)+1013904223)>>>0)>>>6)%n;
    for (let i=0;i<1152;i++) {
        let src=rules[i%rules.length]+'\n'+rules[pick(rules.length)];
        for(let j=0;j<i%5;j++) {
            let a=pick(src.length+1), b=Math.min(src.length,a+pick(5));
            src=src.slice(0,a)+inserts[pick(inserts.length)]+src.slice(b);
        }
        let broken=null;
        try {strict.parse(src);} catch(e) {
            const m=/^No parse at (\d+)$/.exec(e.message); if(!m)throw e; broken=+m[1];
        }
        let hash=2166136261, count=0;
        parser.parse(src).iterate({enter(n){
            for (const x of [n.type.id,n.from,n.to,n.tree===null?1:0])hash=Math.imul(hash^x,16777619);
            count++;
        }});
        console.log(JSON.stringify([src.split('').map(c=>c.charCodeAt(0)),broken,count,hash>>>0]));
    }
} finally { rmSync(dir,{recursive:true,force:true}); }
