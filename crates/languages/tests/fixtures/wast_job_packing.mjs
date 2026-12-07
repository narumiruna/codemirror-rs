// node wast_job_packing.mjs <offline archive directory>
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const root = mkdtempSync(join(tmpdir(), 'wast-job-packing-'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), root, {offline:true});
    const {wastLanguage} = await load('@codemirror/lang-wast');
    function signature(tree) {
        let depth = 0, nodes = 0, hash = 2166136261;
        tree.iterate({enter(n) {
            ++nodes;
            for (const word of [depth++, n.type.id, n.from, n.to, Number(!n.tree)])
                hash = Math.imul(hash ^ word, 16777619) >>> 0;
        }, leave() { --depth; }});
        return [nodes, hash];
    }
    for (const strict of [false,true]) {
        const parser = wastLanguage.parser.configure({strict});
        for (const [depth, fill] of [[0,0],[1,4],[2,1016],[2,1017],[2,1018],[2503,1021]]) {
            const text = '('.repeat(depth) + 'i32 "' + 'x'.repeat(fill) + '🦀"' + ')'.repeat(depth);
            const cuts = [...new Set([0, depth, depth+1, depth+6, text.length-depth-1, text.length-1])].sort((a,b)=>a-b);
            const stages = cuts.map(cut => {
                const job = parser.startParse(text);
                job.stopAt(cut);
                let tree;
                while (!(tree = job.advance())) {}
                return [cut, signature(tree)];
            });
            console.log(JSON.stringify({strict, depth, fill, stages, full:signature(parser.parse(text))}));
        }
    }
} finally { rmSync(root, {recursive:true, force:true}); }
