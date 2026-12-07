// node lezer_deep_recovery.mjs <offline archive root> > lezer_deep_recovery.json
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

function summary(tree) {
    let count = 0, errors = 0, missing = 0, maxDepth = 0, level = 0, hash = 2166136261;
    tree.iterate({
        enter(n) {
            if (n.type.isError) {
                errors++;
                if (n.from === n.to) missing++;
            }
            maxDepth = Math.max(level, maxDepth);
            for (const word of [level++, n.type.id, n.from, n.to])
                hash = Math.imul(hash ^ word, 16777619) >>> 0;
            count++;
        },
        leave() { level--; },
    });
    return {count, errors, missing, maxDepth, hash};
}
const scratch = mkdtempSync(join(tmpdir(), 'cm-lezer-deep-'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch, {offline: true});
    const {lezerLanguage} = await load('@codemirror/lang-lezer');
    const depth = 16384, fill = 4200, postfix = 500;
    const nested = `R { ${'('.repeat(depth)}x${')'.repeat(depth)} }\nS { y }`;
    const rows = {};
    const operators = n => `R { "${'a'.repeat(fill)}"${'?'.repeat(n)} }\nS { y }`;
    for (const [id,source] of [['unknown', '@unknown\n' + nested], ['clean', nested],
        ['postfix', operators(postfix)], ['ordinary', operators(20)]]) {
        const tree = lezerLanguage.parser.parse(source);
        let strict = null;
        try { lezerLanguage.parser.configure({strict:true}).parse(source); } catch (err) {
            strict = Number(/^No parse at (\d+)$/.exec(err.message)[1]);
        }
        if ((strict == null) !== (id === 'ordinary')) throw new Error(`unexpected strict result: ${id}`);
        rows[id] = {summary:summary(tree),strict};
    }
    console.log(JSON.stringify({depth,fill,postfix,rows}));
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
