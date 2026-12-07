// node crates/state/tests/fixtures/text_children.mjs <archive-root>
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const root = mkdtempSync(join(tmpdir(), 'codemirror-text-children.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), root);
    const {Text, ChangeSet} = await load('@codemirror/state');
    const ids = new Map(), docs = [];
    function record(op, doc) {
        const nodes = [];
        function visit(node) {
            if (ids.has(node)) return ids.get(node);
            const id = ids.size;
            ids.set(node, id);
            let hash = 2166136261;
            for (const line of node.toJSON()) {
                for (let i = 0; i < line.length; i++) hash = Math.imul(hash ^ line.charCodeAt(i), 16777619);
                hash = Math.imul(hash ^ 65536, 16777619);
            }
            nodes.push([id, node.length, node.lines, hash >>> 0, node.children?.map(visit) ?? null]);
            return id;
        }
        const id = visit(doc);
        console.log(JSON.stringify({op, id, nodes}));
        docs.push(doc);
        return docs.length - 1;
    }
    function make(n) {
        const lines = Array.from({length: n}, (_, i) => i % 11 === 0 ? '' : i % 7 === 0 ? 'x\n\r' : String(i));
        return record(['lines', n], Text.of(lines));
    }
    function slice(d, from, to) { return record(['slice', d, from, to], docs[d].slice(from, to)); }
    function append(a, b) { return record(['append', a, b], docs[a].append(docs[b])); }
    function edit(d, specs) {
        return record(['edits', d, specs], ChangeSet.of(specs.map(([from, to, ins]) => ({from, to, insert: docs[ins]})), docs[d].length).apply(docs[d]));
    }
    const small = make(1), a = make(31), b = make(32), c = make(33), d = make(96);
    make(1);
    for (const i of [small, a, b, c, d]) slice(i, 0, docs[i].length);
    slice(d, docs[d].line(33).from, docs[d].line(64).to);
    slice(d, docs[d].line(33).from + 1, docs[d].line(64).to);
    append(b, b);
    const joined = append(c, d);
    append(small, joined);
    append(joined, small);
    const big = make(2201);
    const inner = slice(big, docs[big].line(129).from, docs[big].line(2048).to);
    append(inner, inner);
    const edited = edit(big, [[65, 67, a], [67, 73, c], [800, 801, d]]);
    edit(edited, [[0, docs[edited].length, inner]]);
    edit(big, []);
    edit(big, [[20, 20, inner], [20, 20, d], [20, 20, c]]);
    edit(big, [[20, 21, small], [21, 26, a], [26, 27, small]]);
    // A series of small edits exercises retained children and rebalanced seams.
    let current = big;
    for (let i = 0; i < 12; i++) {
        const from = docs[current].line(200 + i).from + 1;
        current = edit(current, [[from, from + i, [small, a, b, c][i % 4]]]);
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
