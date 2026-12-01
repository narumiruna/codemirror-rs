// Replay stock quote input inside JSON fenced code with original byte offsets.
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';
import {projectedOffsets, projectInput} from './editor_line_offsets.mjs';

const scratch = mkdtempSync(join(tmpdir(), 'cm-markdown-json-quotes.'));
try {
    const {load} = pinnedModules(process.argv[2], scratch);
    const {EditorState, EditorSelection} = await load('@codemirror/state');
    const {LanguageDescription} = await load('@codemirror/language');
    const {closeBrackets, insertBracket} = await load('@codemirror/autocomplete');
    const {markdown} = await load('@codemirror/lang-markdown');
    const {json, jsonLanguage} = await load('@codemirror/lang-json');
    const host = markdown({codeLanguages: [LanguageDescription.of({name: 'JSON', support: json()})]});
    const cases = [
        ['existing string opener', '猫\n\n```json\n[¦"a"]\n```'],
        ['inside string punctuation', '```json\n["! ¦?"]\n```'],
        ['ordinary value gap', '```json\r\n{ "猫": ¦ }\r\n```\r\n'],
        ['inside segmented string', '> ```json\r\n> [\r\n> "💡 ! ¦?"\r\n> ]\r\n> ```'],
        ['before segmented string', '> ```json\r\n> [\r\n> ¦"💡"\r\n> ]\r\n> ```'],
        ['between two mounts', '```json\n["x"]\n```\n\n? ¦!\n\n```json\n["y"]\n```'],
        ['second mount after UTF-8', '```json\n["💡"]\n```\n\n```json\n[¦"y"]\n```'],
        ['mixed multiple carets', '```json\n[¦"a", "! ¦?"]\n```'],
        ['both mounts at string openers', '```json\n[¦"a"]\n```\n\n```json\n[¦"b"]\n```'],
    ];
    for (const [name, marked] of cases) {
        let source = '';
        const heads = [];
        for (const char of marked) {
            if (char === '¦') heads.push(source.replace(/\r\n?/g, '\n').length);
            else source += char;
        }
        const before = projectedOffsets(source);
        const state = EditorState.create({doc: source, selection: EditorSelection.create(heads.map(at => EditorSelection.cursor(at))),
            extensions: [EditorState.allowMultipleSelections.of(true), closeBrackets(), host]});
        const tx = insertBracket(state, '"');
        const next = tx ? projectInput(source, tx) : null;
        const afterHeads = tx ? tx.newSelection.ranges.map(r => projectedOffsets(next).byteAt(r.head)) : null;
        const regions = jsonLanguage.findRegions(state).map(({from,to}) => [before.byteAt(from), before.byteAt(to)]);
        console.log(JSON.stringify({name, source, heads: heads.map(at => before.byteAt(at)), regions, next, afterHeads}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
