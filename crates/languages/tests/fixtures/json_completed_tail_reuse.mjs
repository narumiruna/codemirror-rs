// node crates/languages/tests/fixtures/json_completed_tail_reuse.mjs <archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const scratch = mkdtempSync(join(tmpdir(), 'codemirror-json-completed.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {jsonLanguage} = await load('@codemirror/lang-json');
    const {TreeFragment} = await load('@lezer/common');
    const prefix = '[\n', item = '  ["猫 😀", 0],\n', count = 850, tail = '  "end"\n]';
    const doc = prefix + item.repeat(count) + tail;
    const at = doc.lastIndexOf('end');
    const insert = 'β🧪';
    const edited = doc.slice(0, at) + insert + doc.slice(at + 3);
    const rawBytes = text => Buffer.byteLength(text.replaceAll('\n', '\r\n'));
    const collect = root => {
        const trees = new Set(), pending = [...root.children];
        while (pending.length) {
            const tree = pending.pop();
            trees.add(tree);
            if (tree.children) pending.push(...tree.children);
        }
        return trees;
    };
    const snapshot = tree => {
        let rows = 0, leaf;
        tree.iterate({enter: node => {
            rows++;
            if (node.name == 'String' && node.from == at - 1)
                leaf = [node.name, rawBytes(edited.slice(0, node.from)), rawBytes(edited.slice(0, node.to))];
        }});
        return {rows, leaf};
    };
    for (const strict of [false, true]) {
        const parser = jsonLanguage.parser.configure({strict});
        const original = parser.parse(doc);
        const fragments = TreeFragment.applyChanges(TreeFragment.addTree(original), [
            {fromA: at, toA: at + 3, fromB: at, toB: at + insert.length},
        ]);
        const result = parser.parse(edited, fragments);
        assert.equal(result.toString(), parser.parse(edited).toString());
        const retained = collect(original);
        const reused = [...collect(result)].some(tree => retained.has(tree));
        assert(reused);
        console.log(JSON.stringify({strict, prefix, item, count, tail, reused,
            edit: [rawBytes(doc.slice(0, at)), rawBytes(doc.slice(0, at + 3)), insert],
            ...snapshot(result)}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
