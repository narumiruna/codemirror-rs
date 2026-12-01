// Replay: node xml_schema_separator.mjs <offline SHA-512 archive root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

assert.ok(process.argv[2], 'supply the offline archive root');
const scratch = mkdtempSync(join(tmpdir(), 'xml-schema-separator-'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {xml} = await load('@codemirror/lang-xml');
    const {Compartment, EditorState, Text} = await load('@codemirror/state');
    const {CompletionContext} = await load('@codemirror/autocomplete');
    const extension = xml({elements: [
        {name: 'root', children: ['child'], textContent: ['one', 'two']},
        {name: 'child'},
    ]});
    const open = '<root id="😀">', close = '</root>';
    for (const [name, gap] of [
        ['19 units with CRLF', '\r\n' + ' '.repeat(18)],
        ['19 units with LF', '\n' + ' '.repeat(18)],
        ['19 units with literal CR', '\r' + ' '.repeat(18)],
        ['20 units with CRLF', '\r\n' + ' '.repeat(19)],
        ['no intervening line break', ''],
    ]) {
        const doc = open + gap + close;
        const {byteAt, units} = projectedOffsets(doc);
        const pos = units - close.length;
        const policy = new Compartment();
        // Use text lines so the reconfiguration only changes sliceDoc's
        // separator, not the document or its positions. A lone CR stays text.
        let state = EditorState.create({doc: Text.of(doc.split(/\r?\n/)),
            selection: {anchor: pos}, extensions: [extension, policy.of([])]});
        const steps = [];
        for (const separator of [null, '||', '\t'.repeat(24), null]) {
            state = state.update({effects: policy.reconfigure(separator === null
                ? [] : EditorState.lineSeparator.of(separator))}).state;
            const [source] = state.languageDataAt('autocomplete', pos, -1);
            const result = source(new CompletionContext(state, pos, true));
            assert.ok(result, name);
            steps.push({separator, result: {
                from: byteAt(result.from),
                to: result.to == null ? null : byteAt(result.to),
                options: result.options.map(({label, type}) => [label, type]),
            }});
        }
        console.log(JSON.stringify({name, doc, head: byteAt(pos), steps}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
