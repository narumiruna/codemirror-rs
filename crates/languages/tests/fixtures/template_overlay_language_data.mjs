// node template_overlay_language_data.mjs <offline npm archive root> > template_overlay_language_data.jsonl
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local SHA-512-pinned npm archives');
const scratch = mkdtempSync(join(tmpdir(), 'template-overlay-language-data-'));
const units = text => text.split('').map(ch => ch.charCodeAt(0));
const lines = doc => Array.from({length: doc.lines}, (_, i) => units(doc.line(i + 1).text));
const emit = row => console.log(JSON.stringify(row));
try {
    const {load, pins, installed} = pinnedModules(resolve(process.argv[2]), scratch, {offline: true});
    const {EditorState, Text} = await load('@codemirror/state');
    const {forceParsing, syntaxTree} = await load('@codemirror/language');
    const {NodeProp} = await load('@lezer/common');
    const {htmlLanguage} = await load('@codemirror/lang-html');
    const {cssLanguage} = await load('@codemirror/lang-css');
    const {javascriptLanguage} = await load('@codemirror/lang-javascript');
    const {php} = await load('@codemirror/lang-php');
    const {jinja} = await load('@codemirror/lang-jinja');
    const {liquid} = await load('@codemirror/lang-liquid');
    emit({pins: [...installed.keys()].sort().map(name => {
        const {version, integrity} = pins.get(name);
        return [name, version, integrity];
    })});

    function complete(state) {
        const view = {state, dispatch(spec) { this.state = this.state.update(spec).state; }};
        assert(forceParsing(view, state.doc.length, 5000));
        return view.state;
    }
    function snapshot(state) {
        const tree = syntaxTree(state);
        assert.equal(tree.length, state.doc.length);
        const overlay = tree.prop(NodeProp.mounted)?.overlay ?? [];
        const ranges = overlay.map(({from, to}) => [from, to]);
        const data = [-1, 0, 1].map(side => Array.from({length: state.doc.length + 1}, (_, at) => {
            const rows = state.languageDataAt('probe', at, side);
            assert.equal(rows.length, 1);
            return rows[0];
        }).join(''));
        return {lines: lines(state.doc), ranges, data};
    }
    for (const [grammar, language, gap] of [
        ['php', php().language, '<?= $gap ?>'],
        ['jinja', jinja().language, '{{ gap }}'],
        ['liquid', liquid().language, '{{ gap }}'],
    ]) {
        const languages = [['O', language], ['H', htmlLanguage], ['C', cssLanguage], ['J', javascriptLanguage]];
        const start = complete(EditorState.create({doc: Text.of([
            `${gap}<div style="color:r${gap}ed" onclick="f('😀\ud800')" onload=g(1)>`,
            '<style>p { color: red }/*\r\n\udc00*/</style>',
            `<script>f(${gap}1)</script><script></script></div>${gap}`,
        ]), extensions: [EditorState.lineSeparator.of('|'),
            language, ...languages.map(([probe, lang]) => lang.data.of({probe}))]}));
        const before = snapshot(start);
        const from = start.doc.toString().indexOf('😀') + 1;
        // Split the pair, leaving the original units on either side of the new gap.
        const insert = Text.of([gap]);
        const next = complete(start.update({changes: {from, insert}}).state);
        const after = snapshot(next);
        const onlyTemplate = complete(next.update({changes: {from: 0, to: next.doc.length, insert}}).state);
        const withoutHtml = snapshot(onlyTemplate);
        const restored = complete(next.update({changes: {from, to: from + insert.length}}).state);
        assert.deepEqual(snapshot(restored), before);
        assert.deepEqual(snapshot(start), before);
        assert.deepEqual(snapshot(next), after);
        assert.deepEqual(withoutHtml.ranges, []);
        for (const [left, neutral, right] of [before.data, after.data]) {
            for (const kind of 'OHCJ') assert(neutral.includes(kind));
            assert.notEqual(neutral, left);
            assert.notEqual(neutral, right);
        }
        emit({grammar, edit: {from, insert: lines(insert)}, before, after, withoutHtml});
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
