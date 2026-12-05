// node javascript_fixed_utf16.mjs <offline npm archives>
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide offline npm archives');
const archives = resolve(process.argv[2]);
const scratch = mkdtempSync(join(tmpdir(), 'js-fixed-completion.'));
const units = str => str.split('').map(unit => unit.charCodeAt(0));
try {
    const {load, pins} = pinnedModules(archives, scratch);
    for (const {name, version, tarball} of pins.values()) {
        const file = tarball?.split('/').at(-1) ?? `${name.split('/').at(-1)}-${version}.tgz`;
        assert(existsSync(join(archives, name.replace('/', '__'), file)));
    }
    const {EditorState, Text} = await load('@codemirror/state');
    const {indentUnit} = await load('@codemirror/language');
    const {CompletionContext, pickedCompletion, hasNextSnippetField, nextSnippetField} = await load('@codemirror/autocomplete');
    const {javascript, localCompletionSource} = await load('@codemirror/lang-javascript');
    const {html} = await load('@codemirror/lang-html');
    for (const language of ['js', 'ts', 'jsx', 'tsx', 'html']) {
        const options = {typescript: language === 'ts' || language === 'tsx', jsx: language === 'jsx' || language === 'tsx'};
        const extension = language === 'html' ? html() : javascript(options);
        const wrap = lines => language === 'html'
            ? [`🌟<script type="text/typescript">${lines[0]}`, ...lines.slice(1, -1), `${lines.at(-1)}</script>`]
            : lines;
        function query(lines, indent = '    ') {
            const marker = '\u0001';
            let pos, offset = 0;
            const stored = wrap(lines).map(line => {
                const hit = line.indexOf(marker);
                if (hit >= 0) {
                    assert.equal(pos, undefined);
                    pos = offset + hit;
                    line = line.slice(0, hit) + line.slice(hit + 1);
                }
                offset += line.length + 1;
                return line;
            });
            assert.notEqual(pos, undefined);
            const state = EditorState.create({doc: Text.of(stored), selection: {anchor: pos}, extensions: [extension, indentUnit.of(indent)]});
            const sources = state.languageDataAt('autocomplete', pos);
            assert.equal(sources.length, 2, `${language}: ${stored}`);
            assert.equal(sources[1], localCompletionSource);
            const results = [false, true].map(explicit => sources[0](new CompletionContext(state, pos, explicit)));
            return {state, results, pos, lines: stored.map(units)};
        }
        const rows = [
            ['prefix', ['const value = 1;', 'ret\u0001']],
            ['lone units and stored break next to an ASCII suffix', ['/*😀\ud800\r*/', 'fo\u0001']],
            ['implicit miss', ['const value = 1;', ' + \u0001;']],
            ['member expression', ['const value = 1;', 'value.pr\u0001op']],
            ['comment', ['const value = 1;', '// a\u0001b']],
            ['string', ['const value = 1;', '"z\u0001z"']],
            ['declaration name', ['const value = 1;', 'let bo\u0001b = 1;']],
            ['250-unit window', ['const value = 1;', `${'z'.repeat(260)}\u0001`]],
        ];
        if (options.jsx) rows.push(['JSX text', ['const value = 1;', 'const node = <p>a\u0001b</p>']]);
        const [seed] = query(rows[0][1]).results;
        const catalog = seed.options.map(item => [item.label, item.detail ?? null, item.type, typeof item.apply === 'function']);
        const probes = rows.map(([name, text]) => {
            const {results, lines, pos} = query(text);
            return {name, lines, pos, results: results.map(result => {
                if (!result) return null;
                const valid = new RegExp(`^(?:${result.validFor.source})$`, result.validFor.flags);
                return [result.from, result.to ?? null, ['', 'a_1', 'x y', '\udc00'].map(value => valid.test(value))];
            })};
        });
        const label = options.typescript ? 'interface' : 'for', detail = options.typescript ? 'definition' : 'loop';
        const action = query(['/*😀\ud800\r*/', `  ${label.slice(0, 2)}\u0001`], '    ');
        const result = action.results[1];
        const item = result.options.find(item => item.label === label && item.detail === detail);
        const frames = [];
        const editor = {
            state: action.state,
            dispatch(tr) {
                this.state = tr.state;
                const pick = tr.annotation(pickedCompletion);
                frames.push({lines: tr.state.doc.toJSON().map(units), selection: tr.state.selection.toJSON(), scroll: tr.scrollIntoView,
                    active: hasNextSnippetField(tr.state), picked: pick ? [pick.label, pick.detail, tr.isUserEvent('input.complete')] : null});
            },
        };
        const dispatch = editor.dispatch.bind(editor);
        item.apply(editor, item, result.from, action.pos);
        while (hasNextSnippetField(editor.state)) nextSnippetField({state: editor.state, dispatch});
        console.log(JSON.stringify({language, catalog, probes, action: {lines: action.lines, pos: action.pos, label, detail, frames}}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
