// node crates/parity-tests/tests/fixtures/liquid_delimited_indent.mjs [archive-root]
// Missing archives are downloaded and SHA-512-checked against the repository pins.
import assert from 'node:assert/strict';
import {mkdtempSync, realpathSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

// Check positions inside each selected construct, not unrelated HTML gaps.
// Bounds are [anchor, offset from its start] in the editor's logical text.
const cases = [
    {name: 'tag following a continued interpolation', source: '  {{\r\nx }}{%\r\n  assign n = 2\r\n%}',
        start: ['{%'], edit: ['  {{', '\t{{']},
    {name: 'multiple earlier siblings move the base', source: '  {{\nx }}{{\ny }}{%\n  assign n = 2\n%}',
        start: ['{%']},
    {name: 'HTML text beginning before the opener line',
        source: '  {% raw %}a{% endraw %}pre\n   two {%\n  assign n = 2\n%}', start: ['{%\n', 1]},
    {name: 'a node at the start of the opener line does not move the base',
        source: 'start\n   text {%\n  assign n = 2\n%}', start: ['{%', 1]},
    {name: 'the last child can align an inline-comment tag', source: 'prefix  {% # note %}',
        start: ['{%', 1]},
    {name: 'skipped inline comment before a later-line expression', source: '  {{ # skip\r\n   x\r\n}}',
        start: ['{{', 1]},
    {name: 'tag with no explicit opener in a liquid statement',
        source: '{% liquid\n  echo price | times: tax\n%}'},
    {name: 'tablerow inherits the surrounding liquid Tag rule',
        source: '{% liquid\n  tablerow row in rows\n    echo row\n  endtablerow\n%}',
        edit: ['tablerow row in rows\n    echo row\n  endtablerow', 'for row in rows\n    echo row\n  endfor']},
    {name: 'tablerow inherits the surrounding ForDirective rule',
        source: '{% liquid\n  for j in jobs\n    tablerow r in j\n      echo r\n    endtablerow\n  endfor\n%}'},
    {name: 'bare tablerow body uses the HTML rule', source: '{% tablerow row in rows %}\nbody\n{% endtablerow %}',
        start: ['body'], end: ['body', 3]},
    {name: 'whitespace control in Tag uses textual closing, not the closer node',
        source: '{%- if x\n-%}{% endif %}', start: ['{%-', 1], end: ['-%}', 2]},
    {name: 'whitespace control in EndTag uses the actual closer node',
        source: '  {% if x %}\n   x\n   {% -\n      endif\n     -%}', start: ['{% -', 1]},
    {name: 'simulated breaks in an interpolation after a grapheme and tab',
        source: '🧑‍🍳\t{{    x\r\n| upcase\r\n}}', start: ['{{', 1]},
    {name: 'an automatic range rule after a multiline tag opener',
        source: '  {% assign r =\r\n   (\r\n      1..4\r\n)\r\n%}', start: ['{%', 1]},
    {name: 'missing closer enters the unfinished interpolation through EOF',
        source: '  {{\r\n  x.\r\n    ', start: ['{{', 1], edit: ['x.\n    ', 'x\r\n}}']},
];

const root = mkdtempSync(join(realpathSync(tmpdir()), 'cm-liquid-delimited-indent.'));
try {
    const {load, pins, installed} = pinnedModules(resolve(process.argv[2] ?? root), root);
    const {EditorState} = await load('@codemirror/state');
    const {IndentContext, getIndentation, indentUnit} = await load('@codemirror/language');
    const {liquidLanguage} = await load('@codemirror/lang-liquid');
    const create = doc => EditorState.create({doc, extensions: [
        liquidLanguage, indentUnit.of('   '), EditorState.tabSize.of(8),
    ]});
    console.log(JSON.stringify({packages: [...installed.keys()].sort().map(name => {
        const {version, integrity} = pins.get(name);
        return {name, version, integrity};
    })}));

    function inspect(state, source, {start, end}) {
        const {byteAt} = projectedOffsets(source);
        const text = state.doc.toString();
        const bound = ([anchor, offset = 0]) => {
            const at = text.indexOf(anchor);
            assert(at >= 0, anchor);
            return at + offset;
        };
        const from = start ? bound(start) : 0, to = end ? bound(end) : text.length;
        const rows = [];
        for (let at = from; at <= to; at++) {
            const unit = text.charCodeAt(at);
            if (unit >= 0xdc00 && unit <= 0xdfff) continue;
            const query = options => getIndentation(new IndentContext(state, options), at);
            rows.push([byteAt(at), [query(), query({simulateBreak: at}),
                query({simulateBreak: at, simulateDoubleBreak: true}),
                query({overrideIndentation: from => from === 0 ? 7 : -1})]]);
        }
        return rows;
    }

    for (const test of cases) {
        const {name, source, edit} = test;
        const state = create(source);
        const before = inspect(state, source, test);
        const row = {name, source, before};
        if (edit) {
            const [remove, insert] = edit;
            const from = state.doc.toString().indexOf(remove);
            assert(from >= 0, remove);
            const to = from + remove.length;
            const tr = state.update({changes: {from, to, insert}});
            const {byteAt} = projectedOffsets(source);
            const buffer = Buffer.from(source);
            const next = Buffer.concat([
                buffer.subarray(0, byteAt(from)), Buffer.from(insert), buffer.subarray(byteAt(to)),
            ]).toString();
            assert.equal(tr.state.doc.toString(), next.replaceAll('\r\n', '\n'));
            const after = inspect(tr.state, next, test);
            assert.deepEqual(after, inspect(create(next), next, test), name);
            assert.deepEqual(before, inspect(state, source, test), name);
            row.edit = {from: byteAt(from), to: byteAt(to), insert, after};
        }
        console.log(JSON.stringify(row));
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
