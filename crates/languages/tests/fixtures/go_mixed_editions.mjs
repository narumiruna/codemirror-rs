// node go_mixed_editions.mjs <offline archives> > go_mixed_editions.jsonl
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const dir = mkdtempSync(join(tmpdir(), 'go-editions-'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), dir, {offline: true});
    const {goLanguage} = await load('@codemirror/lang-go');
    const {TreeFragment, NodeProp} = await load('@lezer/common');
    function editions(name, head, form, count, stops) {
        let doc = head + form.repeat(count), fragments = [];
        const history = [];
        for (const [search, start, insert, target] of stops) {
            let change = null;
            if (search !== null) {
                const from = doc.indexOf(search, start), to = from + 1;
                assert(from >= 0);
                change = [from, to, insert];
                fragments = TreeFragment.applyChanges(fragments, [{fromA: from, toA: to,
                    fromB: from, toB: from + insert.length}]);
                doc = doc.slice(0, from) + insert + doc.slice(to);
            }
            const job = goLanguage.parser.startParse(doc, fragments);
            if (target !== null) job.stopAt(target);
            let tree, rounds = 0;
            do { rounds++; tree = job.advance(); } while (!tree);
            const objects = [], shares = history.map(() => []);
            let hash = 2166136261;
            const word = x => { hash = Math.imul(hash ^ x, 16777619); };
            function visit(o, at, depth) {
                for (const [i, map] of history.entries()) {
                    if (map.has(o)) shares[i].push([objects.length, map.get(o)]);
                }
                objects.push(o);
                for (const x of [depth, o.children ? o.type.id : -1, at, at + o.length,
                    o.children ? o.prop(NodeProp.lookAhead) ?? 0 : 0]) word(x);
                if (o.children) o.children.forEach((c, i) => visit(c, at + o.positions[i], depth + 1));
                else for (const w of o.buffer) word(w);
            }
            visit(tree, 0, 0);
            if (history.length === 4) {
                const exclusive = shares.filter((refs, i) => refs.some(([j]) =>
                    !shares.some((s, k) => k !== i && s.some(([id]) => id === j))));
                assert(exclusive.length >= 3);
            }
            let depth = 0, nodes = 0, named = 2166136261;
            tree.iterate({enter(n) {
                nodes++;
                for (const w of [depth++, n.type.id, n.from, n.to, +!n.tree]) named = Math.imul(named ^ w, 16777619);
            }, leave() { depth--; }});
            console.log(JSON.stringify({name, head, form, count, target, change, rounds,
                physical: [objects.length, hash >>> 0], named: [nodes, named >>> 0], shares}));
            fragments = TreeFragment.addTree(tree, fragments, target !== null);
            history.push(new Map(objects.map((o, i) => [o, i])));
        }
    }
    const full = [null, 0, '', null];
    editions('functions', '', 'func F(arg int) { use(arg); };\n', 700, [full,
        ['F(', 8800, 'renamed', 14000], ['F(', 600, 'X', 5000], ['F(', 300, 'longName', 3000], full]);
    editions('dense repairs', 'package p\n', 'var v = f(x.)\n', 4800, [full,
        ['p\n', 0, 'newPackage', 61000], ['v =', 48000, 'changed', null]]);
} finally { rmSync(dir, {recursive: true, force: true}); }
