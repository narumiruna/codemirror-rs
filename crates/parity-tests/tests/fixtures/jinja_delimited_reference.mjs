// node crates/parity-tests/tests/fixtures/jinja_delimited_reference.mjs [archive-root]
// Archives are SHA-512-checked against docs/codemirror-upstream.json.
import assert from 'node:assert/strict';
import {mkdtempSync, realpathSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets, projectInput} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

const cases = [
    {name: 'tag after a continued interpolation',
        source: '\t{{ "café😀"\r\n    }}{%\r\n    set n = 2\r\n%}', lines: [3, 4], edit: ['\t', '  ']},
    {name: 'reference skips more than one sibling',
        source: '  {{\nx }}{{\n    y }}{%\n   set n = 2\n%}', lines: [4, 5]},
    {name: 'automatic interpolation rule also uses the reference',
        source: '  {{\nx }}{{\n    y\n}}', lines: [3, 4]},
    {name: 'text spanning a line start moves the reference again',
        source: '  {% if ready %}\r\n \t{{ x\r\n    }}{%\r\n       set n = 2\r\n%}\r\n  {%- endif %}',
        lines: [4, 5]},
    {name: 'reference across an HTML overlay',
        source: '<section>\n  {{ x\n    }}{%\n  set n = 2\n%}\n</section>',
        lines: [4, 5], overrideLine: 2},
    {name: 'aligned tag does not use the reference',
        source: '  {{\n    x }}{% set n =\n      2\n%}', lines: [3, 4]},
    {name: 'statement still uses its own opening line',
        source: '  {{\n    x }}{% if value %}\n  {{ data }}\n{% endif %}', lines: [3]},
];

const root = mkdtempSync(join(realpathSync(tmpdir()), 'cm-jinja-reference.'));
try {
    const {load, pins, installed} = pinnedModules(resolve(process.argv[2] ?? root), root);
    const {EditorState} = await load('@codemirror/state');
    const {getIndentation, IndentContext, indentUnit} = await load('@codemirror/language');
    const {jinjaLanguage} = await load('@codemirror/lang-jinja');
    const open = doc => EditorState.create({doc, extensions: [
        jinjaLanguage, indentUnit.of('   '), EditorState.tabSize.of(8),
    ]});
    console.log(JSON.stringify({packages: [...installed.keys()].sort().map(name => {
        const {version, integrity} = pins.get(name);
        return {name, version, integrity};
    })}));

    function inspect(state, source, {lines, overrideLine = 1}) {
        const {byteAt} = projectedOffsets(source);
        const reference = state.doc.line(overrideLine).from;
        const probes = lines.map(line => {
            const at = state.doc.line(line).from;
            const query = options => getIndentation(new IndentContext(state, options), at);
            return [byteAt(at), [query(), query({simulateBreak: at}),
                query({simulateBreak: at, simulateDoubleBreak: true}),
                query({overrideIndentation: from => from === reference ? 7 : -1})]];
        });
        return {overrideAt: byteAt(reference), probes};
    }

    for (const test of cases) {
        const {name, source, edit} = test;
        const state = open(source);
        const before = inspect(state, source, test);
        const row = {name, source, before};
        if (edit) {
            const [remove, insert] = edit;
            const from = state.doc.toString().indexOf(remove);
            assert(from >= 0, remove);
            const to = from + remove.length;
            const transaction = state.update({changes: {from, to, insert}});
            const updated = projectInput(source, transaction);
            const after = inspect(transaction.state, updated, test);
            assert.deepEqual(after, inspect(open(updated), updated, test), name);
            assert.deepEqual(before, inspect(state, source, test), name);
            const {byteAt} = projectedOffsets(source);
            row.edit = {from: byteAt(from), to: byteAt(to), insert, after};
        }
        console.log(JSON.stringify(row));
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
