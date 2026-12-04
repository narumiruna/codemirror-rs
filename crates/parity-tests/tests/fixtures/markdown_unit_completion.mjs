// node markdown_unit_completion.mjs <offline-archive-root> > markdown_unit_completion.jsonl
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local npm archives');
const archives = resolve(process.argv[2]);
const scratch = mkdtempSync(join(tmpdir(), 'markdown-unit-completion-'));
const units = s => Array.from({length: s.length}, (_, i) => s.charCodeAt(i));
try {
    const {pins, load, installed} = pinnedModules(archives, scratch, {offline: true});
    const {EditorState, Text} = await load('@codemirror/state');
    const {CompletionContext} = await load('@codemirror/autocomplete');
    const {markdown} = await load('@codemirror/lang-markdown');
    const support = markdown();
    const initial = EditorState.create({doc: '<', extensions: support});
    const [source] = initial.languageDataAt('autocomplete', 1, -1);
    assert(source);
    const catalog = source(new CompletionContext(initial, 1, true)).options;
    const packages = [...installed.keys()].sort().map(key => {
        const {name, version, integrity} = pins.get(key);
        return {name, version, integrity};
    });
    console.log(JSON.stringify({packages, options: catalog}));
    function capture(name, marked, options = {}) {
        const lines = typeof marked === 'string' ? marked.split('\n') : marked.slice();
        const caretLine = lines.findIndex(line => line.includes('¦'));
        assert(caretLine >= 0);
        const at = lines[caretLine].indexOf('¦');
        lines[caretLine] = lines[caretLine].replace('¦', '');
        const doc = Text.of(lines), pos = doc.line(caretLine + 1).from + at;
        const active = options.disabled ? markdown({completeHTMLTags: false}) : support;
        const extensions = options.separator ? [active, EditorState.lineSeparator.of(options.separator)] : active;
        const state = EditorState.create({doc, extensions});
        const explicit = options.explicit ?? false;
        const present = state.languageDataAt('autocomplete', pos, -1).includes(source);
        const result = present ? source(new CompletionContext(state, pos, explicit)) : null;
        const candidates = ['<', '<div', '<\ud800', '<😀', '<·:_-.', '<a ', '<a\r', '<a\n', '</a', ''];
        if (result) assert.strictEqual(result.options, catalog);
        console.log(JSON.stringify({name, lines: lines.map(units), pos, explicit, present,
            disabled: options.disabled ?? false, separator: units(options.separator ?? ''),
            result: result && {from: result.from, to: result.to, prefix: units(state.sliceDoc(result.from, result.to)),
                validity: candidates.map(input => [units(input), result.validFor.test(input)])}}));
    }
    capture('empty prefix must type an opener', 'plain¦', {explicit: true});
    capture('exact opener', '<¦');
    capture('tag prefix in prose', '😀 text <di¦');
    capture('partial pair', 'literal <a\ud83d¦\ude00');
    capture('lone surrogate in tag prefix', '<\ud800¦');
    capture('25-unit window includes opener', '<' + 'a'.repeat(24) + '¦');
    capture('26-unit window loses opener', '<' + 'a'.repeat(25) + '¦');
    capture('no slash in prose prefix', '</a¦');
    capture('space blocks prose prefix', '<a ¦');
    capture('block quote prose', '> before <tag¦');
    capture('literal CR blocks tag prefix', ['before <a\r¦']);
    capture('custom separator participates in the prefix', ['plain', 'b¦'], {separator: '<'});
    capture('link label blocks the prefix', '[<ta¦](x)');
    capture('image label blocks the prefix', '![<ta¦](x)');
    capture('fenced code blocks the prefix', '```text\n<ta¦\n```');
    capture('indented code blocks the prefix', '    <ta¦');
    capture('processing instruction blocks the prefix', '<?code <ta¦ ?>');
    capture('HTML overlay masks the prose source', '<div>\n<ta¦\n</div>');
    capture('HTML comment overlay masks the prose source', '<!-- <ta¦ -->');
    capture('disabled prose completion', '<di¦', {disabled: true});
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
