// Replay Enter and typed input using the stock JSON parser and command/filter.
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';
import {projectedOffsets} from './editor_line_offsets.mjs';

const root = mkdtempSync(join(tmpdir(), 'cm-json-viewport-setup.'));
try {
    const {load} = pinnedModules(process.argv[2], root);
    const {EditorState, Text} = await load('@codemirror/state');
    const {indentOnInput} = await load('@codemirror/language');
    const {insertNewlineAndIndent} = await load('@codemirror/commands');
    const {json} = await load('@codemirror/lang-json');
    const cases = [
        ['Enter splits the spaced array', '[  |  ]', null, 'enter', ''],
        ['Enter splits a nested object', '{"x": { | }}', null, 'enter', ''],
        ['Enter within a string does not split bracket text', '{"x": "[  |  ]"}', null, 'enter', ''],
        ['typed closing bracket', '{"💡": [\n 0\n       |\n}', null, 'input.type', ']'],
        ['typed closing brace', '{\n  "x": 0\n      |', null, 'input.type', '}'],
        ['typed closer with literal CR in its reference line', '  {\r      "💡": [\n 0\n       |\n}', '||', 'input.type', ']'],
        ['completion reindents', '[\n1\n   |', null, 'input.complete', ']'],
        ['paste does not reindent', '[\n1\n   |', null, 'input.paste', ']'],
        ['input beyond the stock prefix cap', '[\n1\n' + ' '.repeat(200) + '|', null, 'input.type', ']'],
    ];
    for (const [name, marked, separator, command, insert] of cases) {
        const pos = marked.indexOf('|');
        const raw = marked.replace('|', '');
        const doc = separator === null ? raw : Text.of(raw.split('\n'));
        const anchor = marked.slice(0, pos).replace(/\r\n/g, '\n').length;
        const extensions = [json(), indentOnInput(), separator === null ? [] : EditorState.lineSeparator.of(separator)];
        const state = EditorState.create({doc, selection: {anchor}, extensions});
        let result;
        if (command === 'enter') {
            insertNewlineAndIndent({state, dispatch(tr) { result = tr.state; }});
        } else {
            result = state.update({changes: {from: anchor, insert}, selection: {anchor: anchor + insert.length}, userEvent: command}).state;
        }
        const output = result.doc.toString();
        console.log(JSON.stringify({name, raw, separator, command, insert,
            head: projectedOffsets(raw).byteAt(anchor), output,
            selection: projectedOffsets(output).byteAt(result.selection.main.head)}));
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
