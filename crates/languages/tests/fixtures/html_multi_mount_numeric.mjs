// node html_multi_mount_numeric.mjs <offline npm archives>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide the offline npm archives');
const root = mkdtempSync(join(tmpdir(), 'html-strict-multi-mount-'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), root, {offline: true});
    const {htmlLanguage} = await load('@codemirror/lang-html');
    const {cssLanguage} = await load('@codemirror/lang-css');
    const {javascriptLanguage} = await load('@codemirror/lang-javascript');
    const {EditorState} = await load('@codemirror/state');
    const {syntaxTree} = await load('@codemirror/language');
    const {NodeProp, IterMode} = await load('@lezer/common');
    const data = [htmlLanguage.data.of({trace: 'H'}), cssLanguage.data.of({trace: 'C'}),
        javascriptLanguage.data.of({trace: 'J'})];
    const empty = '<style></style>';
    const sheet = '<style>a{color:red}</style>';
    const script = '<script>x()</script>';
    const attributes = '<div onclick="x()" style="color:red">😀</div>';
    const unquoted = '<img style=x onclick=x()>';
    const scriptAttr = '<script style="color:green" onclick="y()">x()</script>';
    const cases = [
        ['several sibling bodies', sheet + script + empty, 3],
        ['two attributes in one opener', attributes, 2],
        ['attributes and mounted body share an ancestor', scriptAttr, 3],
        ['many mounts repeatedly split a suffix', unquoted.repeat(12), 24],
        ['multiple mounts below a non-mount element', '<div>' + sheet + script + empty + attributes + '</div>', 5],
        ['explicit text prevents side 4 from reaching the mounts', ' '.repeat(1024) + attributes + scriptAttr, 5],
        ['explicit text separates two buffers', script + ' '.repeat(1024) + sheet, 2],
        ['wide element separates two buffers', script + '<b>' + 'α'.repeat(1024) + '</b>' + sheet, 2],
        ['balanced repeated content comes before the suffix', '<b>x</b>'.repeat(250) + attributes + scriptAttr, 5],
        ['unpaired unit in a body beside a second mount', '<script>/*\udc00*/x</script>' + attributes, 3],
        ['look through an empty body and a bracketed overlay', empty + attributes, 3],
    ];
    const sides = [-3, -2, -1, -0.5, -0, 0, 0.5, 1, 2, 3, 4, NaN, Infinity, -Infinity];
    for (const [name, doc, expectedMounts] of cases) {
        const state = EditorState.create({doc, extensions: [htmlLanguage.configure({strict: true}), data]});
        const permissive = EditorState.create({doc, extensions: [htmlLanguage, data]});
        const tree = syntaxTree(state);
        assert.equal(tree.length, doc.length, name);
        let mounts = 0;
        const cursor = tree.cursor(IterMode.ExcludeBuffers | IterMode.IgnoreMounts);
        do {
            if (cursor.node.prop(NodeProp.mounted)) mounts++;
        } while (cursor.next());
        assert.equal(mounts, expectedMounts, name);
        const samples = [];
        let previous;
        for (let at = 0; at <= doc.length + 1; at++) {
            const row = sides.map(side => state.languageDataAt('trace', at, side)[0]).join('');
            const ordinary = sides.map(side => permissive.languageDataAt('trace', at, side)[0]).join('');
            assert.equal(ordinary, row, `${name}: default vs strict at ${at}`);
            assert.equal(row.length, sides.length);
            if (row !== previous) samples.push([at, row]);
            previous = row;
        }
        console.log(JSON.stringify({name, units: doc.split('').map(unit => unit.charCodeAt(0)),
            sides: sides.map(side => Object.is(side, -0) ? '-0' : String(side)), samples}));
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
