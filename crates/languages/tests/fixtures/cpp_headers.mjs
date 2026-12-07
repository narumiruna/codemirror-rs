// node cpp_headers.mjs <offline npm archives> [<extracted usr/include>]
import assert from 'node:assert/strict';
import {createHash} from 'node:crypto';
import {mkdtempSync, readFileSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const files = [
    ['c++/15/bits/predefined_ops.h', '18f5aacab724424cc61615cd66c66dab04439e8876c8a40e80045d4ec7fff5b0'],
    ['c++/15/bits/move.h', 'c75af1d3f0c48e44547409ce43274adbd8790b1fb63926bdfb8fabfb7960f6bc'],
    ['c++/15/bits/stl_pair.h', '7bacbe91fbb29537f676b9549953c21f2b85880aa79bcd04abea487966389231'],
    ['c++/15/bits/unique_ptr.h', 'e380ad67a2b5f7f1a90f0e9d8cae254d733b09433425a14f3ca16e8c253ed2a6'],
    ['c++/15/span', '36b595d9e170543f13f961dd7be08881aabf50205807d5cffd7f20b54e56a349'],
    ['c++/15/optional', '92ef82c491c1349505c4867683106c648e1e315c25d05fa50782f26ed1f75db1'],
    ['c++/15/concepts', '63f21868cebad3f5577623dc1f1c13e65bc8f4e41621632250ca4f5db9cf87c3'],
    ['stdio.h', '7b9d4ea5a3d988998113785f389c635428dbfd25f503197d81688ec9ef0149fa'],
    ['assert.h', 'efd33a1d9224c27a176166d18e82d39630a4bd8ae8956ff5f09d9b40afae693a'],
];
const dir = mkdtempSync(join(tmpdir(), 'cpp-headers-'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), dir, {offline: true});
    const {parser} = (await load('@codemirror/lang-cpp')).cppLanguage;
    const strict = parser.configure({strict: true});
    function snapshot(doc) {
        let error = null;
        try { strict.parse(doc); } catch (e) {
            const match = /^No parse at (\d+)$/.exec(e.message);
            if (!match) throw e;
            error = +match[1];
        }
        let depth = 0;
        const rows = [];
        parser.parse(doc).iterate({
            enter(n) { rows.push([depth++, n.type.id, n.from, n.to, +!n.tree]); },
            leave() { depth--; },
        });
        return [error, rows];
    }
    if (process.argv[3]) {
        for (const [name, hash] of files) {
            const bytes = readFileSync(join(process.argv[3], name));
            assert.equal(createHash('sha256').update(bytes).digest('hex'), hash, name);
            const doc = bytes.toString('utf8');
            // ASCII gives strict errors and tree ranges the same coordinates on both APIs.
            assert.equal(doc.length, bytes.length);
            const cut = doc.length >> 1, insert = '>> /* edit */';
            console.log(JSON.stringify([name, doc, cut, insert, [doc, doc.slice(0, cut),
                doc.slice(0, cut) + insert + doc.slice(cut)].map(snapshot)]));
        }
    } else {
        for (const [prefix, part, count, suffix] of [
            ['using R = ', 'T<', 4, 'X>>>>;'],
            ['auto x = a', '+a', 1300, ';'],
        ]) {
            const [err, rows] = snapshot(prefix + part.repeat(count) + suffix);
            let hash = 2166136261;
            for (const row of rows) for (const value of row) hash = Math.imul(hash ^ value, 16777619);
            console.log(JSON.stringify([prefix, part, count, suffix, err, rows.length, hash >>> 0]));
        }
    }
} finally { rmSync(dir, {recursive: true, force: true}); }
