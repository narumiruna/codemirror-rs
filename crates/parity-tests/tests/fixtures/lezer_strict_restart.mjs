// node lezer_strict_restart.mjs <pinned archive directory>
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';
const dir = mkdtempSync(join(tmpdir(), 'cm-lezer-strict-restart-'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), dir, {offline:true});
    const {lezerLanguage} = await load('@codemirror/lang-lezer');
    const {TreeFragment} = await load('@lezer/common');
    const {EditorState} = await load('@codemirror/state');
    const doc = EditorState.create({doc: '// 😀\r\n@top Main {\r\n' + '  "hi"\r\n'.repeat(750) + '})'}).doc.toString();
    const parser = lezerLanguage.parser.configure({strict:true});
    let fragments = [];
    for (const cutoff of [3000,5000,5268,5269]) {
        const job = parser.startParse(doc, fragments);
        job.stopAt(cutoff);
        let rounds=0, tree=null, error=null, frontier=0;
        try {
            do { frontier=job.parsedPos; rounds++; tree=job.advance(); } while(!tree);
        } catch(e) {
            const match=/^No parse at (\d+)$/.exec(e.message);
            if(!match) throw e;
            error=Number(match[1]);
        }
        console.log(JSON.stringify({cutoff, rounds, frontier, end:tree?.length ?? null,error}));
        if(tree) fragments=TreeFragment.addTree(tree,fragments,true);
    }
} finally { rmSync(dir,{recursive:true,force:true}); }
