// node crates/languages/tests/fixtures/json_structural_reuse.mjs <archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const scratch = mkdtempSync(join(tmpdir(), 'codemirror-json-structural.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {parser} = await load('@lezer/json');
    const {TreeFragment} = await load('@lezer/common');
    const pad = ' '.repeat(64);
    const payload = Array.from({length: 2200}, (_, i) => i % 13).join(',');
    const middle = `,20,21,${pad}{"marker":"😀","values":[${payload}]}${pad},22,23,`;
    const first = '["🧪x"'.length;
    for (const [before, after, source] of [
        [`[0${middle}1]`, `["🧪x"${middle}false]`],
        [`[0\n${middle}\n1]`, `["🧪x"\n${middle}\nfalse]`, `["🧪x"\r\n${middle}\r\nfalse]`],
    ]) {
        const last = before.length - 2;
        const seed = parser.parse(before);
        const fragments = TreeFragment.applyChanges(TreeFragment.addTree(seed), [
            {fromA: 1, toA: 2, fromB: 1, toB: first},
            {fromA: last, toA: last + 1, fromB: last + first - 2, toB: after.length - 1},
        ]);
        const hot = parser.parse(after, fragments), cold = parser.parse(after);
        const object = tree => tree.topNode.getChild('Array').getChild('Object');
        assert(object(seed).tree);
        assert.equal(object(hot).tree, object(seed).tree);
        assert.notEqual(object(cold).tree, object(seed).tree);
        assert.equal(source?.replaceAll('\r\n', '\n') ?? after, after);
        const byteAt = at => Buffer.byteLength(source
            ? after.slice(0, at).replaceAll('\n', '\r\n')
            : after.slice(0, at));
        function rows(tree) {
            const out = [];
            let depth = 0;
            tree.iterate({
                enter: n => { out.push(`${depth++} ${n.type.id} ${byteAt(n.from)} ${byteAt(n.to)}\n`); },
                leave: () => { depth--; },
            });
            return out;
        }
        const coldRows = rows(cold);
        assert.deepEqual(rows(hot), coldRows);
        let hash = 0xcbf29ce484222325n;
        for (const byte of Buffer.from(coldRows.join(''))) {
            hash = BigInt.asUintN(64, (hash ^ BigInt(byte)) * 0x100000001b3n);
        }
        const at = object(hot);
        console.log(JSON.stringify({rows: coldRows.length, hash: hash.toString(16),
            object: [byteAt(at.from), byteAt(at.to)]}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
