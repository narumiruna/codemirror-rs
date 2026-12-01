// Replay: node xml_schema_text_window.mjs <offline SHA-512 archive root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

assert.ok(process.argv[2], 'supply the offline archive root');
const scratch = mkdtempSync(join(tmpdir(), 'xml-schema-text-window-'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {xml} = await load('@codemirror/lang-xml');
    const {EditorState} = await load('@codemirror/state');
    const {CompletionContext, insertCompletionText} = await load('@codemirror/autocomplete');
    const open = '<root id="😀">';
    const close = '</root>';
    let raw = open + '\r\n' + '\t'.repeat(16) + '\r\uFEFF ' + close;
    let state = EditorState.create({
        doc: raw,
        selection: {anchor: projectedOffsets(raw).units - close.length},
        extensions: xml({elements: [
            {name: 'root', children: ['zeta', 'alpha'], textContent: ['yes', 'no']},
            {name: 'zeta'},
            {name: 'alpha'},
        ]}),
    });

    const head = () => state.selection.main.head;
    function record(step, action = {}) {
        const {byteAt} = projectedOffsets(raw);
        assert.equal(state.doc.toString(), raw.replace(/\r\n?/g, '\n'));
        const [source] = state.languageDataAt('autocomplete', head(), -1);
        const result = source(new CompletionContext(state, head(), true));
        const row = {step, ...action, doc: raw, head: byteAt(head()), result: result && {
            from: byteAt(result.from), to: result.to == null ? null : byteAt(result.to),
            labels: result.options.map(option => option.label),
        }};
        console.log(JSON.stringify(row).replaceAll('\u0085', '\\u0085').replaceAll('\uFEFF', '\\uFEFF'));
        return result;
    }
    function replaceRaw(from, to, insert) {
        const bytes = Buffer.from(raw);
        raw = Buffer.concat([bytes.subarray(0, from), Buffer.from(insert), bytes.subarray(to)]).toString();
    }
    function edit(step, from, to, insert) {
        const {byteAt} = projectedOffsets(raw);
        const change = [byteAt(from), byteAt(to), insert];
        state = state.update({changes: {from, to, insert}}).state;
        replaceRaw(...change);
        return record(step, {change});
    }

    record('20 units');
    edit('19 units', head() - 1, head(), '');
    edit('not JavaScript whitespace', head() - 1, head(), '\u0085');
    edit('restore whitespace', head() - 1, head(), '\uFEFF');
    edit('same width with LF', open.length, open.length + 1, '\n');
    const beforePick = edit('restore CRLF', open.length, open.length + 1, '\r\n');
    const picked = beforePick.options.find(option => option.label === 'yes');
    const from = beforePick.from, to = beforePick.to ?? head();
    const {byteAt} = projectedOffsets(raw);
    state = state.update(insertCompletionText(state, picked.label, from, to)).state;
    replaceRaw(byteAt(from), byteAt(to), picked.label);
    record('accepted text', {pick: picked.label});
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
