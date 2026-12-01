// Replay editor indentation and mount ranges with JSON fenced code.
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';
import {projectedOffsets} from './editor_line_offsets.mjs';

const scratch = mkdtempSync(join(tmpdir(), 'cm-markdown-json-lines.'));
try {
    const {load} = pinnedModules(process.argv[2], scratch);
    const {EditorState, Text} = await load('@codemirror/state');
    const {LanguageDescription, getIndentation} = await load('@codemirror/language');
    const {markdown} = await load('@codemirror/lang-markdown');
    const {json, jsonLanguage} = await load('@codemirror/lang-json');
    const host = markdown({codeLanguages: [LanguageDescription.of({name: 'JSON', support: json()})]});
    const header = '猫 😀\r\n\r\n```json\r\n';
    const body = '  {\r      "💡": [\r\n 0,\r\n "( x )"\r\n  ]\r\n}';
    const cases = [
        ['default fence', header + body + '\r\n```\r\n', null],
        ['custom separator with literal CR', header + body + '\r\n```\r\n', '||'],
        ['explicit LF with CR content', '```json\n' + body.replaceAll('\r\n','\n') + '\n```', '\n'],
        ['literal CR whitespace before a closer', '```json\n {\n "x": [\n 0\r   ]\n }\n```', '||'],
    ];
    function snapshot(state, source) {
        const {byteAt} = projectedOffsets(source);
        const text = state.doc.toString();
        const regions = jsonLanguage.findRegions(state);
        const positions = [];
        for (const {index} of text.matchAll(/[\[\]{}]|0/g)) {
            if (regions.some(r => r.from < index && index < r.to)) {
                positions.push([byteAt(index), getIndentation(state, index)]);
            }
        }
        return {source, regions: regions.map(({from,to}) => [byteAt(from),byteAt(to)]), positions};
    }
    for (const [name, raw, separator] of cases) {
        const doc = separator === null ? raw : Text.of(raw.split(/\r?\n/));
        const state = EditorState.create({doc, extensions: [host, separator === null ? [] : EditorState.lineSeparator.of(separator)]});
        const at = raw.indexOf('0');
        const before = snapshot(state, raw);
        const units = raw.slice(0,at).replace(/\r\n/g, '\n').length;
        const after = snapshot(state.update({changes: {from: units, to: units + 1, insert: '100'}}).state,
            raw.slice(0,at) + '100' + raw.slice(at + 1));
        console.log(JSON.stringify({name, separator, before, after, edit: Buffer.byteLength(raw.slice(0,at))}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
