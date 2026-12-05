// node crates/parity-tests/tests/fixtures/angular_template_folds.mjs ARCHIVES SCRATCH
// To disable downloads, set PATH to a directory with tar and gzip but no curl.
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {join, resolve} from 'node:path';
import {projectedOffsets, projectInput} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

const cases = [
    {
        name: 'interpolation beats an earlier HTML opener',
        source: '<p>🦀</p>\r\n<section\r\n  class="é">{{ build({\r\n    key: 1,\r\n  }) }}\r\n  <p>tail</p>\r\n</section>',
        joinAfter: '<section',
    },
    {
        name: 'outermost same-line HTML opener wins',
        source: '<main><section>{{ build({\n    key: 1,\n}) }}\n</section>\n</main>',
    },
    {
        name: 'same-line HTML opener wins inside an earlier element',
        source: '<main\n  id="root"><section>{{ build({\n    key: 1,\n}) }}\n</section>\n</main>',
    },
    {
        name: 'use the earlier HTML opener if the interpolation has no fold',
        source: '<section\n  id="root">{{ value +\n    another }}\n</section>',
    },
    {
        name: 'a binding expression folds before the opening tag ends',
        source: '<comp\n  [item]="build({\n    key: 1,\n  })">🦀\n</comp>',
    },
    {
        name: 'an event statement block folds before the opening tag ends',
        source: '<comp\n  (click)="if (ready) {\n    run()\n  }">é\n</comp>',
    },
    {
        name: 'an interpolated ordinary attribute folds before the opening tag ends',
        source: '<comp\n  aria-label="é {{ build({\n    key: 1,\n  }) }}">\n</comp>',
    },
];

assert.equal(process.argv.length, 4, 'usage: node angular_template_folds.mjs ARCHIVES SCRATCH');
const root = mkdtempSync(join(resolve(process.argv[3]), 'angular-template-fold-pins.'));
const now = Date.now;
try {
    const {load, installed, pins} = pinnedModules(resolve(process.argv[2]), root);
    const {angular, angularLanguage} = await load('@codemirror/lang-angular');
    const {foldable, syntaxTreeAvailable} = await load('@codemirror/language');
    const {EditorState} = await load('@codemirror/state');
    // Complete the small parses even when a process is preempted during their 20 ms budget.
    Date.now = () => 4_000_000;
    const support = angular();
    assert.equal(support.language, angularLanguage);
    const create = doc => EditorState.create({doc, extensions: support});

    function folds(state, source) {
        const {byteAt, units} = projectedOffsets(source);
        assert.equal(state.doc.length, units);
        assert(syntaxTreeAvailable(state));
        return Array.from({length: state.doc.lines}, (_, i) => {
            const {from, to} = state.doc.line(i + 1);
            const fold = foldable(state, from, to);
            return fold ? [byteAt(fold.from), byteAt(fold.to)] : null;
        });
    }

    console.log(JSON.stringify({capture: '@codemirror/lang-angular template folds (original UTF-8 byte ranges)',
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
            const from = doc.indexOf(joinAfter) + joinAfter.length;
            const to = from + 1;
            assert.equal(doc[from], '\n');
            const {byteAt} = projectedOffsets(source);
            const start = byteAt(from), end = byteAt(to);
            const removed = Buffer.from(source).subarray(start, end).toString();
            assert.equal(removed, '\r\n');
            const insert = ' ';
            const transaction = state.update({changes: {from, to, insert}});
            const updated = projectInput(source, transaction);
            const after = folds(transaction.state, updated);
            assert.deepEqual(after, folds(create(updated), updated));
            const restored = transaction.state.update({changes: {from, to: from + insert.length, insert: removed}}).state;
            assert.equal(restored.doc.toString(), doc);
            assert.deepEqual(folds(restored, source), before);
            assert.deepEqual(folds(state, source), before);
            edit = {from: start, to: end, insert, after};
        }
        console.log(JSON.stringify({name, source, before, edit}));
    }
} finally {
    Date.now = now;
    rmSync(root, {recursive: true, force: true});
}
