// node crates/parity-tests/tests/fixtures/vue_expression_fold.mjs ARCHIVES SCRATCH
// Set PATH to a directory that contains only tar and gzip (no curl fallback).
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {join, resolve} from 'node:path';
import {projectedOffsets} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

const cases = [
    {
        name: 'an interpolation fold wins when its HTML element starts on an earlier line',
        source: '<p>🦀</p>\r\n<section\r\n  class="x">{{ build({\r\n    key: 1,\r\n  }) }}\r\n  <p>tail</p>\r\n</section>',
        joinAfter: '<section',
    },
    {
        name: 'the outermost same-line element wins over the interpolation',
        source: '<main><section>{{ {\n  key: 1,\n} }}\n</section>\n</main>',
    },
    {
        name: 'a same-line element wins even inside an element that starts earlier',
        source: '<main\n  id="root"><section>{{ {\n    key: 1,\n  } }}\n</section>\n</main>',
    },
    {
        name: 'the earlier element supplies the fold if the interpolation cannot fold',
        source: '<section\n  id="root">{{ value +\n    another }}\n</section>',
    },
    {
        name: 'a multiline directive keeps its own fold before the HTML opener ends',
        source: '<Widget\n  :value="{\n    key: 1,\n  }">\n  <p>tail</p>\n</Widget>',
    },
];

assert.equal(process.argv.length, 4, 'usage: node vue_expression_fold.mjs ARCHIVES SCRATCH');
const root = mkdtempSync(join(resolve(process.argv[3]), 'vue-expression-fold-pins.'));
try {
    const {load, installed, pins} = pinnedModules(resolve(process.argv[2]), root);
    const {vue} = await load('@codemirror/lang-vue');
    const {EditorState} = await load('@codemirror/state');
    const {foldable, syntaxTree} = await load('@codemirror/language');
    const support = vue();
    const create = doc => EditorState.create({doc, extensions: support});

    function folds(state, source) {
        const {byteAt, units} = projectedOffsets(source);
        assert.equal(syntaxTree(state).length, units);
        return Array.from({length: state.doc.lines}, (_, i) => {
            const {from, to} = state.doc.line(i + 1);
            const fold = foldable(state, from, to);
            return fold ? [byteAt(fold.from), byteAt(fold.to)] : null;
        });
    }

    console.log(JSON.stringify({capture: '@codemirror/lang-vue expression folds (UTF-8 byte ranges)',
        pins: [...installed.keys()].sort().map(name => {
            const {version, integrity} = pins.get(name);
            return [name, version, integrity];
        })}));
    for (const {name, source, joinAfter} of cases) {
        const state = create(source);
        const before = folds(state, source);
        let edit;
        if (joinAfter) {
            const doc = state.doc.toString();
            const start = doc.indexOf(joinAfter);
            assert(start >= 0);
            const from = start + joinAfter.length;
            const to = from + 1;
            assert.equal(doc[from], '\n');
            const {byteAt} = projectedOffsets(source);
            const startByte = byteAt(from), endByte = byteAt(to);
            const bytes = Buffer.from(source);
            const removed = bytes.subarray(startByte, endByte).toString();
            assert.equal(removed, '\r\n');
            const insert = ' ';
            const updated = Buffer.concat([bytes.subarray(0, startByte), Buffer.from(insert), bytes.subarray(endByte)]).toString();
            const changed = state.update({changes: {from, to, insert}}).state;
            assert.equal(changed.doc.toString(), updated.replaceAll('\r\n', '\n'));
            const after = folds(changed, updated);
            assert.deepEqual(after, folds(create(updated), updated));
            const restored = changed.update({changes: {from, to: from + insert.length, insert: removed}}).state;
            assert.equal(restored.doc.toString(), doc);
            assert.deepEqual(folds(restored, source), before);
            edit = {from: startByte, to: endByte, insert, after};
        }
        console.log(JSON.stringify({name, source, before, edit}));
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
