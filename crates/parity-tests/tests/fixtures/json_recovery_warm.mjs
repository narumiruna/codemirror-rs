// node json_recovery_warm.mjs <local npm archives> > json_recovery_warm.jsonl
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local npm archives');
const scratch = mkdtempSync(join(tmpdir(), 'json-recovery-warm-'));
const realNow = Date.now;
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {json, jsonLanguage} = await load('@codemirror/lang-json');
    const {EditorState} = await load('@codemirror/state');
    const {forceParsing, syntaxTree} = await load('@codemirror/language');
    Date.now = () => 1;
    function publish(state) {
        const view = {state, dispatch(spec) { this.state = this.state.update(spec).state; }};
        assert.ok(forceParsing(view, state.doc.length, 1000));
        assert.equal(syntaxTree(view.state).length, state.doc.length);
        return view.state;
    }
    function rows(tree) {
        let depth = 0;
        const result = [];
        tree.iterate({enter(n) { result.push([depth++, n.name, n.from, n.to]); }, leave() { depth--; }});
        return result;
    }
    function objectRecord(tree) {
        let record = null;
        tree.iterate({enter(n) { if (n.name === 'Object') record = n.tree; }});
        return record;
    }
    for (const [name, size, n, left, right, insert, payload = 'a'] of [
        ['4097', 4097, 1500, 64, 64, null],
        ['shifted-4097', 4097, 1500, 64, 64, 2],
        ['4096', 4096, 1500, 64, 64, null],
        ['4098', 4098, 1500, 64, 64, null],
        ['wider-6144', 6144, 2048, 40, 96, null],
        ['wide-8192', 8192, 2500, 54, 72, null],
        ['above-native-pack-8193', 8193, 2500, 54, 72, null],
        ['above-native-pack-both', 12000, 2500, 54, 72, null],
        ['unicode-shifted', 4608, 1100, 48, 65, 2, '😀'],
        ['left-8', 4097, 1500, 64, 64, 8],
        ['right-read', 4097, 1500, 64, 64, 1582],
        ['right-1647', 4097, 1500, 64, 64, 1647],
        ['right-1648', 4097, 1500, 64, 64, 1648],
        ['right-1648-original', 4098, 1500, 64, 64, 1648],
        ['packed-509', 4097, 500, 64, 64, null],
        ['direct-1009', 4097, 1000, 64, 64, null],
        ['packed-1009', 4097, 1000, 0, 0, null],
    ]) {
        const head = `[0,20,21,${' '.repeat(left)}{"m":"${payload.repeat(n)}",}${' '.repeat(right)},22,23,`;
        const pad = size - 4 - head.length - Number(insert !== null);
        const doc = head + ' '.repeat(pad) + '0]';
        const edits = [{from: 1, to: 2, insert: ']'}];
        if (insert !== null) edits.push({from: insert, to: insert, insert: ' '});
        edits.push({from: doc.length - 2, to: doc.length - 1, insert: '[0]'});
        const before = publish(EditorState.create({doc, extensions: json()}));
        const tx = before.update({changes: edits});
        const warmTree = syntaxTree(publish(tx.state));
        const record = objectRecord(syntaxTree(before));
        const shared = record !== null && record === objectRecord(warmTree);
        const hot = rows(warmTree);
        const cold = rows(jsonLanguage.parser.parse(tx.newDoc.toString()));
        assert.equal(tx.newDoc.length, size);
        console.log(JSON.stringify({name, n, left, right, pad, insert, payload, shared, hot, cold}));
    }
    for (const [name, payload, n] of [['split-then-edit', 'a', 1500], ['unicode-resume', '😀', 750]]) {
        const head = `[0,20,21,${' '.repeat(64)}{"m":"${payload.repeat(n)}",}${' '.repeat(64)},22,23,`;
        const pad = 4097 - 4 - head.length;
        const doc = head + ' '.repeat(pad) + '0]';
        let state = publish(EditorState.create({doc, extensions: json()}));
        const revisions = [];
        for (const edits of [
            [{from:1, to:2, insert:']'}, {from:4093, to:4094, insert:'[0]'}],
            [{from:1, to:2, insert:'] '}, {from:4094, to:4095, insert:'1'}],
            [{from:1, to:3, insert:']  '}, {from:4095, to:4096, insert:'2'}],
            [{from:1, to:4, insert:']'}, {from:4096, to:4097, insert:'3'}],
        ]) {
            const old = objectRecord(syntaxTree(state));
            state = publish(state.update({changes: edits}).state);
            const tree = syntaxTree(state);
            revisions.push({edits, shared: old !== null && old === objectRecord(tree), hot: rows(tree),
                cold: rows(jsonLanguage.parser.parse(state.doc.toString()))});
        }
        console.log(JSON.stringify({name, n, left:64, right:64, pad, payload, revisions}));
    }
} finally {
    Date.now = realNow;
    rmSync(scratch, {recursive: true, force: true});
}
