// node crates/parity-tests/tests/fixtures/template_mixed_folding.mjs [archive-root]
// Missing archives are downloaded and checked against docs/codemirror-upstream.json.
import assert from 'node:assert/strict';
import {mkdtempSync, realpathSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

const cases = [
    ['entire body is a template gap', '🦀\r\n<div>{{ name\r\n}}</div>'],
    ['explicit close immediately after gap', '<div>é{{ value\n}}</div>'],
    ['line ends inside a multiline directive close', '<div>\n  <p>one{% if x %}two{% endif\n %}</p>\n</div>'],
    ['implicit close at the next opening tag', '<ul>\n<li>one{{ x\n}}<li>two\n</ul>'],
    ['implicit close at the parent closing tag', '<div>\n<p>one{{ x\n}}</div>'],
    ['inner fold on a line that begins inside the outer gap', '<div>{{ x\n}}<p>foo\nbar</p></div>'],
    ['outer fold is preferred over a template block on the same line', '<div>{% if x %}{{ x\n}}\n{% endif %}</div>'],
    ['line ends inside a multiline directive opener', '<div>{% if x\n%}{{ x }}\n{% endif %}</div>'],
    ['mounted JavaScript block starts before a template gap', '<script>\nif (ok) { {{ x\n }}\n call()\n }\n</script>'],
    ['array opener ends at the trailing edge of a template join', '舟\r\n<script>\r\nconst x = [{{ x }}1,\r\n  2\r\n];\r\n</script>', ['x ', '\r\n']],
    ['array fold end stays after the template join', '<script>\nconst x = [1{{ x\n}}];\n</script>'],
    ['multiline tag delays the array fold start', '<script>\nconst x = [{% if x\n%}é{% endif %}];\n</script>'],
    ['coincident array and template folds use the outer endpoint', '<script>\nconst x = [{% if x %}\n{% endif %}];\n</script>'],
    ['an empty array remains unrecorded across a template seam', '<script>\nconst x = [{{ x\n}}];\n</script>'],
    ['an incomplete Jinja dict does not truncate the script element', '舟\r\n<script>\r\nif (ok) {{{ a }}\r\n  call()\r\n}\r\n</script>\r\n<p>done</p>', ['{{{ a', ': 1}']],
    ['an incomplete Jinja dict preserves the stylesheet and later HTML', '<style>\n.a {{{ a }}}\n</style>\n<section>\n  box\n</section>'],
    ['leading and trailing gaps do not extend the HTML overlay', '{{ x\n}}<div>\n  <p>one{{ y\n}}'],
    ['template-only document keeps its fold', '{% if x %}\n{{ value }}\n{% endif %}'],
    ['tablerow alone supplies no fold', '{% tablerow row in rows %}\r\n{{ row }}\r\n{% endtablerow %}'],
    ['tablerow does not suppress an HTML fold', '<div>{% tablerow row in rows %}\n é {{ row }}\n{% endtablerow %}</div>'],
    ['ordinary for remains foldable', '{% for row in rows %}\n{{ row }}\n{% endfor %}'],
    ['insert a template newline into an otherwise single-line element', '😀\r\n<div>{{ name }}</div>\r\n<p>hi</p>', ['name ', '\r\n']],
];

const root = mkdtempSync(join(realpathSync(tmpdir()), 'cm-template-mixed-folding.'));
try {
    const {load, pins, installed} = pinnedModules(resolve(process.argv[2] ?? root), root);
    const {jinja} = await load('@codemirror/lang-jinja');
    const {liquid} = await load('@codemirror/lang-liquid');
    const {EditorState} = await load('@codemirror/state');
    const {foldable, syntaxTree} = await load('@codemirror/language');
    console.log(JSON.stringify({packages: [...installed.keys()].sort().map(name => {
        const {version, integrity} = pins.get(name);
        return {name, version, integrity};
    })}));

    function nodes(state, source) {
        const {byteAt} = projectedOffsets(source);
        const result = [];
        syntaxTree(state).iterate({enter(node) {
            result.push([node.name, byteAt(node.from), byteAt(node.to)]);
        }});
        return result;
    }

    function folds(state, source) {
        const {byteAt, units} = projectedOffsets(source);
        assert.equal(syntaxTree(state).length, units);
        return Array.from({length: state.doc.lines}, (_, i) => {
            const {from, to} = state.doc.line(i + 1);
            const fold = foldable(state, from, to);
            return fold ? [byteAt(fold.from), byteAt(fold.to)] : null;
        });
    }
    for (const [name, source, change] of cases) {
        for (const factory of [jinja, liquid]) {
            const create = doc => EditorState.create({doc, extensions: [factory()]});
            const state = create(source);
            const row = {name, language: factory.name, source, folds: folds(state, source)};
            const measureNodes = factory === jinja && name.startsWith('an incomplete Jinja');
            if (measureNodes) row.nodes = nodes(state, source);
            if (change) {
                const [needle, insert] = change;
                const start = state.doc.toString().indexOf(needle);
                assert(start >= 0);
                const from = start + needle.length;
                const at = projectedOffsets(source).byteAt(from);
                const bytes = Buffer.from(source);
                const updated = Buffer.concat([bytes.subarray(0, at), Buffer.from(insert), bytes.subarray(at)]).toString();
                const changed = state.update({changes: {from, insert}}).state;
                assert.equal(changed.doc.toString(), updated.replaceAll('\r\n', '\n'));
                const after = folds(changed, updated);
                assert.deepEqual(after, folds(create(updated), updated));
                row.edit = {at, insert, folds: after};
                if (measureNodes) row.edit.nodes = nodes(changed, updated);
            }
            console.log(JSON.stringify(row));
        }
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
