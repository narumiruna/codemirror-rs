// Replay with Node and the directory of SHA-512-pinned npm archives.
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide the directory of local npm archives');
const scratch = mkdtempSync(join(tmpdir(), 'legacy-list-completion.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {languages} = await load('@codemirror/language-data');
    const {forceParsing, StreamLanguage} = await load('@codemirror/language');
    const {CompletionContext, completeFromList} = await load('@codemirror/autocomplete');
    const {markdown} = await load('@codemirror/lang-markdown');
    const {EditorState, Text} = await load('@codemirror/state');
    const stock = new Map();
    for (const entry of languages) {
        const support = await entry.load();
        if (!(support.language instanceof StreamLanguage)) continue;
        const state = EditorState.create({doc: '', extensions: support});
        const list = state.languageDataAt('autocomplete', 0).find(Array.isArray);
        if (!list) continue;
        const result = completeFromList(list)(new CompletionContext(state, 0, true));
        assert.equal(result.from, 0);
        assert(result.options.every(option => typeof option.label === 'string' && !option.type));
        const options = result.options.map(option => option.label);
        stock.set(entry.name, options);
        console.log(JSON.stringify({name: entry.name, options}));
    }

    const csharp = languages.find(entry => entry.name === 'C#');
    const clojure = languages.find(entry => entry.name === 'Clojure');
    assert(csharp && clojure);
    const fences = markdown({codeLanguages: [csharp, clojure]});
    const probes = [
        ['C#', 'priv|', false], ['C#', '|', false], ['C#', '|', true],
        ['C#', 'é😀pub|', false], ['C#', 'prefix\rsta|', false],
        ['C#', 'prefix\r\nsta|', false], ['C#', 'call.|', false], ['C#', 'call.|', true],
        ['C#', 'x'.repeat(251) + '|', false],
        ['Clojure', 'é (map-index|', false], ['Clojure', '(str/jo|', false],
        ['Clojure', '(let [a 1]\r(as->|', false],
        ['HTTP', 'Accept|', true],
        ['C#', '# 説明 😀\r\n\r\n```csharp\r\n  pub|\n```', false, true],
        ['C#', '> ```csharp\r\n> 😀pub|\n> ```', false, true],
        ['Clojure', '> ```clojure\r\n> (map-index|\n> ```', false, true],
    ];
    for (const [name, marked, explicit, mounted = false] of probes) {
        const entry = languages.find(entry => entry.name === name);
        const at = marked.indexOf('|');
        const source = marked.replace('|', '');
        const offset = projectedOffsets(source.slice(0, at)).units;
        const {units, byteAt} = projectedOffsets(source);
        for (const separator of (marked.includes('\r') && !mounted ? [null, '||'] : [null])) {
            const input = separator === null ? source : Text.of(source.split(/\r?\n/));
            const view = {state: EditorState.create({doc: input, extensions: [
                mounted ? fences : await entry.load(),
                separator === null ? [] : EditorState.lineSeparator.of(separator),
            ]}), dispatch(spec) { this.state = this.state.update(spec).state; }};
            assert(forceParsing(view, units, 5000));
            const list = view.state.languageDataAt('autocomplete', offset).find(Array.isArray);
            const value = list ? completeFromList(list)(new CompletionContext(view.state, offset, explicit)) : null;
            if (value) assert.deepEqual(value.options.map(option => option.label), stock.get(name));
            console.log(JSON.stringify({name, source, at: byteAt(offset), explicit, mounted, separator,
                result: value ? {from: byteAt(value.from), to: value.to == null ? null : byteAt(value.to)} : null}));
        }
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
