// node html_numeric_side.mjs <offline npm archives> > html_numeric_side.json
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local SHA-512-pinned npm archives');
const scratch = mkdtempSync(join(tmpdir(), 'html-numeric-side-'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch, {offline: true});
    const {EditorState} = await load('@codemirror/state');
    const {html, htmlLanguage} = await load('@codemirror/lang-html');
    const {cssLanguage} = await load('@codemirror/lang-css');
    const {javascriptLanguage} = await load('@codemirror/lang-javascript');
    const doc = '<script>😀</script><div style="color:red" onclick=run()>x</div>';
    const markers = [[htmlLanguage, 'H'], [cssLanguage, 'C'], [javascriptLanguage, 'J']];
    const data = markers.map(([language, probe]) => language.data.of({probe}));
    const state = EditorState.create({doc, extensions: [html(), data]});
    const at = (position, side) => state.languageDataAt('probe', position, side);

    const controls = ['😀', 'color', 'run'].map(text => {
        const position = doc.indexOf(text) + 1;
        const marker = at(position, -1);
        assert.equal(marker.length, 1);
        for (const side of [-0, 1]) assert.deepEqual(at(position, side), marker);
        return [position, marker[0]];
    });
    const unsupported = [NaN, -Infinity, Infinity, -0.5, 0.5, -3, 3, -4, 5];
    const root = at(0, NaN);
    assert.equal(root.length, 1);
    for (const side of unsupported) {
        for (let position = 0; position <= doc.length + 1; position++) {
            assert.deepEqual(at(position, side), root, `side ${side}, position ${position}`);
        }
    }
    console.log(JSON.stringify({doc, controls, unsupported: unsupported.map(String), root: root[0]}));
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
