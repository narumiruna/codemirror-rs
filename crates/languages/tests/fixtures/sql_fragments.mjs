// node sql_fragments.mjs target/cm-reference/archives > sql_fragments.json
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const scratch = mkdtempSync(join(tmpdir(), 'cm-sql-fragments-'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch, {offline:true});
    const sql = await load('@codemirror/lang-sql');
    const {TreeFragment} = await load('@lezer/common');
    const cases = [];
    for (const [dialect, error, inner, shape] of [['StandardSQL', 'select a..b;', false, 'words'], ['PostgreSQL', 'select (a;', true, 'words'], ['SQLite', '', false, 'words'], ['MySQL', '', false, 'recovered'], ['Cassandra', '', true, 'path']]) {
        const pad = 'select 0; '.repeat(30);
        const words = shape === 'path' ? 'a.'.repeat(620) + 'id' : (shape === 'recovered' ? 'tab..name ' : '') + 'col '.repeat(310);
        const wide = 'select ' + 'item '.repeat(14) + '(' + words + ') from tab; ';
        const before = pad + error + ' ' + pad + wide + pad + wide + pad + wide + pad;
        const at = inner ? before.indexOf('item') : 7, tail = before.lastIndexOf('0');
        const changes = [{fromA: at, toA: at+1, fromB: at, toB: at+3}, {fromA:tail, toA:tail+1, fromB:tail+2, toB:tail+4}];
        const after = before.slice(0,at) + 'abc' + before.slice(at+1,tail) + '23' + before.slice(tail+1);
        const parser = sql[dialect].language.parser;
        const old = parser.parse(before);
        const edited = parser.parse(after, TreeFragment.applyChanges(TreeFragment.addTree(old), changes));
        function snapshot(tree) {
            let hash = 2166136261, depth = 0, errors = 0;
            const wide = [];
            tree.iterate({enter(n) {
                for (const v of [depth++, n.type.id, n.from, n.to]) hash = Math.imul(hash ^ v,16777619) >>> 0;
                if (n.type.isError) errors++;
                if (n.to - n.from > 1024 && ['Statement','Parens','CompositeIdentifier'].includes(n.name)) wide.push([n.from,n.to,n.tree]);
            }, leave() {depth--}});
            return {hash, errors, wide};
        }
        const initial = snapshot(old), current = snapshot(edited);
        const shared = current.wide.flatMap(([lo,hi,tree]) => {
            const found = initial.wide.find(row => row[2] && row[2] === tree);
            return found ? [[found[0],lo,hi]] : [];
        });
        if (!shared.length || snapshot(parser.parse(after)).hash !== current.hash) throw new Error('expected pinned shared Trees');
        cases.push({dialect,error,inner,shape,at,tail,oldHash:initial.hash,hash:current.hash,errors:current.errors,shared});
    }
    console.log(JSON.stringify(cases));
} finally { rmSync(scratch,{recursive:true,force:true}); }
