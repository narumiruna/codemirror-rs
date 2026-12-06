// node html_strict_single_mount_numeric.mjs <offline npm archives>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide the offline npm archives');
const root = mkdtempSync(join(tmpdir(), 'html-strict-single-mount-'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), root, {offline: true});
    const {htmlLanguage} = await load('@codemirror/lang-html');
    const {cssLanguage} = await load('@codemirror/lang-css');
    const {javascriptLanguage} = await load('@codemirror/lang-javascript');
    const {EditorState} = await load('@codemirror/state');
    const {syntaxTree} = await load('@codemirror/language');
    const {NodeProp, IterMode} = await load('@lezer/common');
    const strict = htmlLanguage.configure({strict: true});
    const extensions = [strict, htmlLanguage.data.of({trace: 'H'}),
        cssLanguage.data.of({trace: 'C'}), javascriptLanguage.data.of({trace: 'J'})];
    const cases = [
        ['small-buffer', '<script>ok();</script>'],
        ['empty-body', '<style></style>'],
        ['wide-explicit-body', '<script>\n' + 'a'.repeat(1019) + '</script>'],
        ['after-wide-text', ' '.repeat(1024) + '<script>x</script>'],
        ['before-wide-element', '<script>x</script><div>' + 'x'.repeat(1024) + '</div>'],
        ['quoted-overlay', '<div style="color:red">😀</div>'],
        ['unquoted-overlay', '<div style=x></div>'],
        ['nested-body', '<' + 'a'.repeat(32) + '><style>x</style></' + 'a'.repeat(32) + '>'],
        ['unpaired-unit', '<script>/*\ud800*/x</script>'],
        ['unmounted', '<div>😀</div>'],
        ['large-repeat', '<b>x</b>'.repeat(300) + '<script>x</script>'],
    ];
    const sides = [-3, -2, -1, -0, 0, 1, 2, 4, 0.5, 3, NaN, Infinity, -Infinity];
    for (const [name, doc] of cases) {
        const state = EditorState.create({doc, extensions});
        const tree = syntaxTree(state);
        assert.equal(tree.length, doc.length, name);
        let mounted = 0;
        const cursor = tree.cursor(IterMode.ExcludeBuffers | IterMode.IgnoreMounts);
        do {
            if (cursor.node.prop(NodeProp.mounted)) mounted++;
        } while (cursor.next());
        assert.equal(mounted, name === 'unmounted' ? 0 : 1);
        const samples = [];
        let previous;
        for (let at = 0; at <= doc.length + 1; at++) {
            const row = sides.map(side => state.languageDataAt('trace', at, side)[0]).join('');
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
