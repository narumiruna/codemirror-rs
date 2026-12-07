// node yaml_mixed_steps.mjs <offline archives>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';
const dir = mkdtempSync(join(tmpdir(), 'yaml-mixed-steps-'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), dir, {offline:true});
    const pkg = await load('@codemirror/lang-yaml');
    const {IterMode, NodeProp} = await load('@lezer/common');
    assert.deepEqual(Object.keys(pkg).sort(), ['yaml', 'yamlFrontmatter', 'yamlLanguage']);
    for (const pieces of [ ['', '---\na: [\ud800, b]\n---\nx: [1, 2]\n'], ['ignore','--','/','-\nkey: [a', '\n}!', ', b]\n---\n--- [\ud801','\n!', ',b]\n'], ['', '---\n---\n'], ['','[a, b]'], ['','---\nvalue: x\n'], ['', '---\nx: ok\n---\n[}'] ]) {
        const input = pieces.join(''), ranges=[];
        let at=0;
        pieces.forEach((p,i) => {if(i%2) ranges.push({from:at, to:at+p.length}); at+=p.length;});
        for (const strategy of ['eof', 'start', 'boundary', 'body', 'inner']) {
            const lang=pkg.yamlFrontmatter({content:pkg.yamlLanguage.configure({strict:true})});
            const job=lang.language.parser.startParse(input, [], ranges);
            const schedule=[], progress=[];
            let tree, error=null;
            for(let i=0;i<160;i++) {
                const pos=job.parsedPos;
                progress.push(pos);
                if ((strategy==='inner' && pos>0 && !schedule.length) || (!i && strategy!=='eof' && strategy!=='inner')) {
                    const stop = strategy==='start'?0:strategy==='boundary'?ranges[0].from+4:strategy==='body'?input.length-3:pos;
                    job.stopAt(stop);schedule.push([i,stop]);
                }
                try {tree = job.advance();} catch(e){assert.match(e.message,/^No parse at \d+$/);error=Number(e.message.slice(12));break;}
                if(tree)break;
            }
            assert.ok(tree || error!==null);
            function rows(t){const out=[];let d=0;t.iterate({mode:IterMode.IgnoreMounts,enter(n){out.push([d++,n.name,n.from,n.to])},leave(){d--}});return out;}
            const mounts=[];
            tree?.iterate({mode:IterMode.IgnoreMounts,enter(n){const m=n.tree?.prop(NodeProp.mounted);if(m)mounts.push([n.name,n.from,n.to,rows(m.tree)]);}});
            console.log(JSON.stringify({units:Array.from({length:input.length},(_,i)=>input.charCodeAt(i)),ranges:ranges.map(r=>[r.from,r.to]),strategy,schedule,progress,outer:tree?rows(tree):null,mounts,error}));
        }
    }
}finally{rmSync(dir,{recursive:true,force:true});}
