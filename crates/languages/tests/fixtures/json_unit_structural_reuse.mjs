// node crates/languages/tests/fixtures/json_unit_structural_reuse.mjs <archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const scratch = mkdtempSync(join(tmpdir(), 'codemirror-json-unit-structural.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {jsonLanguage} = await load('@codemirror/lang-json');
    const {TreeFragment} = await load('@lezer/common');
    const {ChangeSet, Text} = await load('@codemirror/state');
    const parser = jsonLanguage.parser.configure({strict: true});
    const lines = ['["🧪x",20,21,', ' '.repeat(64) + '{"marker":"😀' + 'a'.repeat(4200) + '",',
        '"values":[0,1]}', ' '.repeat(64) + ',22,23,', '1]'];
    const before = Text.of(lines);
    const specs = [
        {from: 2, to: 3, insert: 'ab\ud83d'}, // Keep the old low surrogate in the new pair.
        {from: before.length - 2, to: before.length - 1, insert: 'false'},
    ];
    const edits = ChangeSet.of(specs, before.length);
    const after = edits.apply(before);
    const ranges = [];
    edits.iterChangedRanges((fromA, toA, fromB, toB) => ranges.push({fromA, toA, fromB, toB}));
    const seed = parser.parse(before.toString());
    const fragments = TreeFragment.applyChanges(TreeFragment.addTree(seed), ranges);
    const hot = parser.parse(after.toString(), fragments);
    const cold = parser.parse(after.toString());
    const object = tree => tree.topNode.getChild('Array').getChild('Object');
    assert(object(seed).tree);
    assert.equal(object(hot).tree, object(seed).tree);
    assert.notEqual(object(cold).tree, object(seed).tree);
    assert.equal(object(hot).from, object(seed).from + 2);
    assert.equal(object(hot).to, object(seed).to + 2);
    function rows(tree) {
        let depth = 0;
        const out = [];
        tree.iterate({
            enter: n => { out.push([depth++, n.type.id, n.from, n.to]); },
            leave: () => { depth--; },
        });
        return out;
    }
    assert.deepEqual(rows(hot), rows(cold));
    const units = text => Array.from({length: text.length}, (_, i) => text.charCodeAt(i));
    console.log(JSON.stringify({edits: specs.map(({from, to, insert}) => [from, to, units(insert)]),
        before: rows(seed), after: rows(hot)}));
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
