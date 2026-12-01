// node crates/parity-tests/tests/fixtures/html_final_attribute_recovery.mjs <pinned-archive-directory>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

const scratch = mkdtempSync(join(tmpdir(), 'html-final-attribute-recovery-'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {html} = await load('@codemirror/lang-html');
    const {jsonLanguage} = await load('@codemirror/lang-json');
    const {IterMode, NodeProp, TreeFragment} = await load('@lezer/common');
    const nestedAttributes = [{name: 'payload', tagName: 'Widget', parser: jsonLanguage.parser}];

    function snapshot(tree, source) {
        const bytes = [0];
        let units = 0, byte = 0;
        for (const ch of source) bytes[units += ch.length] = byte += Buffer.byteLength(ch);
        function at(unit) {
            assert.ok(Number.isSafeInteger(bytes[unit]), 'expected an original UTF-8 boundary');
            return bytes[unit];
        }
        const rows = [], mounts = [];
        let depth = 0;
        tree.iterate({mode: IterMode.IgnoreMounts, enter(node) {
            rows.push([depth++, node.name, at(node.from), at(node.to)]);
            const mount = node.tree?.prop(NodeProp.mounted);
            if (!mount) return;
            assert.equal(mount.overlay.length, 1);
            const [{from, to}] = mount.overlay;
            assert.equal(mount.tree.length, to - from);
            mounts.push([mount.tree.type.name, at(node.from + from), at(node.from + to)]);
        }, leave() { depth--; }});
        return {rows, mounts};
    }

    for (const matchClosingTags of [true, false]) {
        for (const selfClosingTags of [false, true]) {
            const parser = html({matchClosingTags, selfClosingTags, nestedAttributes}).language.parser;
            for (const [name, left, insert, right] of [
                ['ordinary opening tag', '<div x=', '<', 'p>tail<b>next</b></div>'],
                ['inline style', '<main>舟🦀\r\n<section style=\r\n', '< \t', 'color:red\r\n >tail</section></main>'],
                ['void opening tag', '<input title=', '<', 'é>tail'],
                ['custom attribute and slash delimiter', '<Widget payload=', '<', '42 />\n<p>next</p>'],
                ['slash in the value', '<Widget payload=', '<', '42/>\n<p>next</p>'],
            ]) {
                const source = left + right, broken = left + insert + right;
                const from = left.length, end = from + insert.length;
                const fragments = (tree, toA, toB) => TreeFragment.applyChanges(
                    TreeFragment.addTree(tree), [{fromA: from, toA, fromB: from, toB}]);
                const initialTree = parser.parse(source);
                const changed = parser.parse(broken, fragments(initialTree, from, end));
                const initial = snapshot(initialTree, source), recovered = snapshot(changed, broken);
                assert.deepEqual(recovered, snapshot(parser.parse(broken), broken), name);
                assert.deepEqual(initial, snapshot(parser.parse(source, fragments(changed, end, from)), source), name);
                console.log(JSON.stringify({name, matchClosingTags, selfClosingTags, source,
                    at: Buffer.byteLength(left), insert, initial, recovered}));
            }
        }
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
