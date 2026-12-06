// node json_recovery_one_edge.mjs <local npm archives>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local npm archives');
const scratch = mkdtempSync(join(tmpdir(), 'json-recovery-one-edge-'));
const realNow = Date.now;
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch, {offline: true});
    const {json, jsonLanguage} = await load('@codemirror/lang-json');
    const {EditorState} = await load('@codemirror/state');
    const {forceParsing, syntaxTree} = await load('@codemirror/language');
    Date.now = () => 1;
    function complete(state) {
        const view = {state, dispatch(spec) { this.state = this.state.update(spec).state; }};
        assert.ok(forceParsing(view, state.doc.length));
        const tree = syntaxTree(view.state);
        assert.equal(tree.length, state.doc.length);
        return [view.state, tree];
    }
    function snapshot(tree) {
        let object = null, depth = 0;
        const rows = [];
        tree.iterate({enter(node) {
            if (node.name === 'Object') object = node.tree;
            rows.push([depth++, node.name, node.from, node.to]);
        }, leave() { depth--; }});
        return {object, rows};
    }
    for (const [name, length, payload, n, baseLeft, right, from, to, insert, tail = '[0]]'] of [
        ['prefix', 4097, 'a', 1000, 64, 64, 1, 2, ']'],
        ['shift', 4097, '😀', 500, 64, 64, 1, 2, '] '],
        ['closed-end', 4097, 'a', 1000, 64, 1, 1, 2, ']'],
        ['threshold', 4096, 'a', 1000, 64, 64, 1, 2, ']'],
        ['packed', 4097, 'a', 1000, 0, 0, 1, 2, ']', '0]'],
        ['nearby', 4097, 'a', 1000, 64, 64, 72, 73, '   '],
    ]) {
        const object = `{"m":"${payload.repeat(n)}",}`;
        const pad = length - `[0,20,21,${object},22,23,${tail}`.length - baseLeft - right;
        const left = baseLeft + (name === 'closed-end' ? pad : 0);
        const after = name === 'closed-end' ? 0 : pad;
        const doc = `[0,20,21,${' '.repeat(left)}${object}${' '.repeat(right)},22,23,${' '.repeat(after)}${tail}`;
        assert.equal(doc.length, length);
        const [before, oldTree] = complete(EditorState.create({doc, extensions: json()}));
        const tx = before.update({changes: {from, to, insert}});
        const [, warmTree] = complete(tx.state);
        const old = snapshot(oldTree), warm = snapshot(warmTree);
        const cold = snapshot(jsonLanguage.parser.parse(tx.newDoc.toString()));
        console.log(JSON.stringify({name, payload, n, left, right, after, tail, from, to, insert,
            shared: old.object !== null && warm.object === old.object, hot: warm.rows, cold: cold.rows}));
    }
} finally {
    Date.now = realNow;
    rmSync(scratch, {recursive: true, force: true});
}
