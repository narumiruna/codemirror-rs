// node crates/languages/tests/fixtures/yaml_nested_flow.mjs target/cm-reference/archives
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const scratch = mkdtempSync(join(tmpdir(), 'yaml-nested-flow-'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch, {offline: true});
    const {yamlLanguage} = await load('@codemirror/lang-yaml');
    const {EditorState} = await load('@codemirror/state');
    const {getIndentation, foldable, ensureSyntaxTree} = await load('@codemirror/language');
    const {TreeFragment} = await load('@lezer/common');
    const parser = yamlLanguage.parser;
    function nodes(tree) {
        const rows = [];
        let depth = 0;
        tree.iterate({enter(n) { rows.push([depth++, n.name, n.from, n.to]); }, leave() { depth--; }});
        return rows;
    }
    const flows = ['}', '\n}\nend', ']', '\n  b]]]', '})'].map(tail => '[[[,' + tail);
    for (const open of ['[[', '[[[', '[[[[', '[[[[[', '{[['])
        for (const closer of ['}', '}}']) flows.push(open + ',,' + closer);
    for (const prefix of ['', '- ', 'key: ']) for (const flow of flows) {
        const source = prefix + flow;
        const state = EditorState.create({doc: source, extensions: yamlLanguage});
        const indent = Array.from({length: source.length + 1}, (_, i) => getIndentation(state, i));
        const folds = Array.from({length: state.doc.lines}, (_, i) => {
            const line = state.doc.line(i + 1), fold = foldable(state, line.from, line.to);
            return fold ? [fold.from, fold.to] : null;
        });
        const tree = nodes(ensureSyntaxTree(state, source.length, 10000));
        assert.deepEqual(tree, nodes(parser.parse(source)));
        const at = source.indexOf(','), input = '😀' + source.slice(0, at) + 'skip' + source.slice(at) + '!';
        const ranges = [{from: 2, to: 2 + at}, {from: 6 + at, to: input.length - 1}];
        console.log(JSON.stringify({source, tree, indent, folds, ranged: nodes(parser.parse(input, [], ranges))}));
    }
    // Keep the fixture small but traverse every node in a real TreeFragment edit.
    function digest(tree) {
        let hash = 0xcbf29ce484222325n;
        for (const byte of Buffer.from(JSON.stringify(nodes(tree))))
            hash = BigInt.asUintN(64, (hash ^ BigInt(byte)) * 0x100000001b3n);
        return hash.toString(16).padStart(16, '0');
    }
    const prefix = 'row: [a, b]\n'.repeat(400) + 'tail: ';
    let tail = '[[[x]]]', tree = parser.parse(prefix + tail);
    for (const insert of ['[[[,}', '[[[v]]]', '[[,,}}', '[[[[[,,}}', '[a,\n b]', '[[[,\n}\nend']) {
        const from = prefix.length;
        const fragments = TreeFragment.applyChanges(TreeFragment.addTree(tree),
            [{fromA: from, toA: from + tail.length, fromB: from, toB: from + insert.length}]);
        tree = parser.parse(prefix + insert, fragments);
        assert.equal(digest(tree), digest(parser.parse(prefix + insert)));
        console.log(JSON.stringify({tail, insert, hash: digest(tree)}));
        tail = insert;
    }
} finally { rmSync(scratch, {recursive: true, force: true}); }
