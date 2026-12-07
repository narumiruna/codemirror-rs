// node lezer_byte_viewport.mjs <offline archive root>
import {mkdtempSync,rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join,resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';
const dir=mkdtempSync(join(tmpdir(),'lezer-byte-viewport-'));
try {
    const {load}=pinnedModules(resolve(process.argv[2]),dir,{offline:true});
    const {lezerLanguage}=await load('@codemirror/lang-lezer');
    const {EditorState}=await load('@codemirror/state');
    const {syntaxTree,ensureSyntaxTree}=await load('@codemirror/language');
    Date.now=()=>0;
    for(const strict of [false,true]) for(const n of [320,690]) {
        const raw='// 🦀 grammar\r\n@top Main { One }\r\nOne { ( '+'@digit | '.repeat(n)+' X ) }\r\nTail { "猫" }';
        let s=EditorState.create({doc:raw,extensions:lezerLanguage.configure({strict})}), previous=[];
        function capture(stage,change) {
            const t=syntaxTree(s),objects=[],layout=[],shared=[];
            function visit(o,at,depth) {
                const j=previous.indexOf(o);if(j!==-1)shared.push([objects.length,j]);
                objects.push(o);
                let hash=0;if(o.buffer){hash=2166136261;for(const w of o.buffer)hash=Math.imul(hash^w,16777619)>>>0;}
                layout.push([depth,o.children?o.type.id:-1,at,at+o.length,hash]);
                o.children?.forEach((c,i)=>visit(c,at+o.positions[i],depth+1));
            }
            visit(t,0,0); previous=objects;
            let h=2166136261,count=0;
            t.iterate({enter(n){count++;for(const x of [n.type.id,n.from,n.to])h=Math.imul(h^x,16777619);}});
            console.log(JSON.stringify({strict,n,stage,change,layout,shared,named:[count,h>>>0]}));
        }
        function finish(){if(!ensureSyntaxTree(s,s.doc.length,Infinity))throw Error('failed to finish');s=s.update({}).state;}
        finish(); capture('initial',null);
        for(const [stage,find,repl] of [
            ['tail','猫',n===320?'猫'+'z'.repeat(1550):'猫🐚'],
            ['head','Main','LongMain'],
            ['body','@digit','@asciiLetter'],
            ...strict?[]:[['break','One { (','One { )'],['keep-error','Tail','Final'],['shift','grammar','new grammar'],['repair','One { )','One { (']],
        ]) {
            const at=s.doc.toString().indexOf(find);if(at<0)throw Error(find);
            s=s.update({changes:{from:at,to:at+find.length,insert:repl}}).state;
            finish();capture(stage,[find,repl]);
        }
    }
}finally{rmSync(dir,{recursive:true,force:true});}
