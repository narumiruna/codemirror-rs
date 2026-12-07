// node rust_service_matrix.mjs <offline archives> [row for a detailed trace]
import {mkdtempSync, rmSync, readFileSync} from 'node:fs';
import {join,resolve} from 'node:path';
import {tmpdir} from 'node:os';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';
const scratch=mkdtempSync(join(tmpdir(),'cm-rust-services-')), saved=Date.now;
try {
    const {load}=pinnedModules(resolve(process.argv[2]),scratch,{offline:true});
    const {rust}=await load('@codemirror/lang-rust');
    const {getIndentation,IndentContext,foldable}=await load('@codemirror/language');
    const {EditorState}=await load('@codemirror/state');
    Date.now=()=>0;
    const inputs=readFileSync(new URL('./rust_recovery_matrix.jsonl',import.meta.url),'utf8').trim().split('\n');
    for (let i=0;i<inputs.length;i+=7){
        if (process.argv[3] && +process.argv[3]!==i) continue;
        const [units]=JSON.parse(inputs[i]), doc=String.fromCharCode(...units);
        const st=EditorState.create({doc,extensions:rust()});
        let hash=2166136261;
        function add(...words){for (const x of words)hash=Math.imul(hash^x,16777619);}
        for(let at=0;at<=doc.length;at++){
            const row=[];
            for(let mode=0;mode<3;mode++){
                const cx=new IndentContext(st,mode===0 ? {} : {simulateBreak:at,simulateDoubleBreak: mode===2,overrideIndentation:p=>p%3===1 ? 5 : -1});
                const indent=getIndentation(cx,at); add(indent??-1); row.push(indent);
            }
            const l=st.doc.lineAt(at);if(l.from===at){let f=foldable(st,l.from,l.to);add(f?.from??-1,f?.to??-1); row.push(f);}
            if(process.argv[3])console.log(JSON.stringify([at,...row]));
        }
        if(!process.argv[3]) console.log(i+'\t'+(hash>>>0));
    }
}finally{Date.now=saved;rmSync(scratch,{recursive:true,force:true});}
