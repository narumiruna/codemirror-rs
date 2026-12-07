// node --stack-size=8192 json_flat_words.mjs <offline archives>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const scratch = mkdtempSync(join(tmpdir(), 'json-flat-'));
const saved = Date.now;
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch, {offline: true});
    const {json, jsonLanguage} = await load('@codemirror/lang-json');
    const {EditorState} = await load('@codemirror/state');
    const {ensureSyntaxTree} = await load('@codemirror/language');
    const {TreeBuffer, TreeFragment} = await load('@lezer/common');
    Date.now = () => 0;

    function snapshot(tree, positions, old = new Set()) {
        const objects = new Set(), todo = [[tree, 0]], leaves = [], look = [];
        let fault = null, shares = 0, count = 0, hash = 2166136261, physical = 2166136261;
        const word = n => { physical = Math.imul(physical ^ n, 16777619); };
        while (todo.length) {
            const [item, at] = todo.pop();
            objects.add(item);
            if (old.has(item)) shares++;
            for (const n of [item instanceof TreeBuffer ? -1 : item.type.id, at, item.length]) word(n);
            if (item instanceof TreeBuffer) {
                for (const n of item.buffer) word(n);
                for (let i = 0; !fault && i < item.buffer.length; i += 4) {
                    if (!item.set.types[item.buffer[i]]) {
                        fault = [item.buffer[i], at + item.buffer[i+1], at + item.buffer[i+2]];
                    }
                }
            } else {
                for (let i = item.children.length - 1; i >= 0; i--) {
                    todo.push([item.children[i], at + item.positions[i]]);
                }
            }
        }
        let failed = false;
        try {
            tree.iterate({enter(n) {
                for (const v of [n.type.id, n.from, n.to, +!n.tree]) hash = Math.imul(hash ^ v, 16777619);
                count++;
                if (!['JsonText','Array','[',']'].includes(n.name)) leaves.push([n.name, n.from, n.to]);
            }});
        } catch (error) {
            if (!(error instanceof TypeError)) throw error;
            failed = true;
        }
        assert.equal(failed, fault !== null);
        for (const at of positions) {
            const n = tree.resolveInner(at, 1);
            look.push([at, n.name, n.from, n.to]);
        }
        return {objects, row: {count, hash: hash >>> 0, leaves, look, fault, physical: physical >>> 0, shares}};
    }

    const gaps = ' '.repeat(1100);
    for (const [key, depth, inner, prefix] of [
        ...[65535,65536,65537].map(w => [String(w), 2503, '"'+'x'.repeat(w-2)+'"', 0]),
        ['space', 2503, '0'+gaps, 0],
        ['unknown', 2502, '[[0'+gaps+']'+gaps+']', 0],
        ['shifted', 2502, '[[0'+gaps+']'+gaps+']', 65536-3605],
    ]) {
        let doc = ' '.repeat(prefix) + '['.repeat(depth) + inner + ']'.repeat(depth);
        let state = EditorState.create({doc, extensions: json()});
        let direct = jsonLanguage.parser.parse(doc), previousDirect, previousState;
        for (const shift of [0,4]) {
            if (shift) {
                const insert = ' '.repeat(shift);
                doc = insert + doc;
                const fragments = TreeFragment.applyChanges(TreeFragment.addTree(direct),
                    [{fromA:0,toA:0,fromB:0,toB:shift}]);
                direct = jsonLanguage.parser.parse(doc, fragments);
                state = state.update({changes:{from:0,insert}}).state;
            }
            const positions = [0,1,10,500,inner.length-1].map(v => v + prefix + depth + shift);
            const a = snapshot(direct, positions, previousDirect);
            const installed = ensureSyntaxTree(state, doc.length, Infinity);
            const b = snapshot(installed, positions, previousState);
            if (!shift) assert.deepEqual(a.row, b.row);
            console.log(JSON.stringify({key, shift, direct: a.row, installed: b.row}));
            previousDirect = a.objects;
            previousState = b.objects;
            state = state.update({}).state;
        }
    }
} finally {
    Date.now = saved;
    rmSync(scratch, {recursive:true, force:true});
}
