// Offline replay: node crates/legacy-modes/tests/fixtures/erlang_anchor_columns.mjs <archive directory>
// Indentation values use UTF-16 columns. Line starts and raw token ranges use UTF-8 bytes.
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {dirname, join, resolve} from 'node:path';
import {pathToFileURL} from 'node:url';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const edit = scalar => `-module(example).\r\n\r\nrender() ->\r\n\tsend("${scalar}", collect(first,\r\nnext,\r\nlast\r\n)\r\n).\r\nidle() -> ok.`;
const cases = [
    ['edit-bmp', edit('β')],
    ['edit-supplementary', edit('🧪')],
    ['ascii', 'run() -> send("x", collect(\nfirst,\nlast\n)).'],
    ['tab-absorbs-width', '\tf("🧪",\tg(first,\nnext\n)\n).', 8, 3],
    ['tab-crosses-stop', '\tf("🧪", \tg(first,\nnext\n)\n).', 8, 3],
    ['tuple-and-list', 'run() -> {"🧪😺", [one,\ntwo\n]\n}.'],
    ['bitstring', 'run() -> {\'🧪\', <<\n10,\n20\n>>\n}.'],
    ['case-clauses', 'read() ->\n\tlog("🧪"), case Value\nof\npattern ->\nvalue\nend.'],
    ['try-clauses', 'read() -> log("🧪"), try\nread_value()\ncatch\nerror:badarg -> missing\nafter\ncleanup()\nend.'],
    ['when-guard', 'check(\'🧪\', Value) when\nis_integer(Value) ->\nok.'],
    ['fun-parameters', 'run() -> wrap("🧪", fun\n(Value) -> Value\nend\n).'],
    ['operator-continuation', 'run() -> collect("🧪", value + tail\n+ next\n).'],
    ['open-string-and-comment', 'run() -> send("🧪\nβ", collect( % comment\n\nnext\n)).'],
];

assert.equal(process.argv.length, 3, 'supply a directory of pinned npm archives');
const archives = resolve(process.argv[2]);
const scratch = mkdtempSync(join(tmpdir(), 'legacy-erlang-anchors.'));
try {
    const {pins, install, load} = pinnedModules(archives, scratch);
    assert.equal(pins.get('@codemirror/legacy-modes').version, '6.5.5');
    // Refuse missing archives instead of letting the loader fetch them.
    for (const name of ['@codemirror/legacy-modes', '@codemirror/streamparser', '@codemirror/language',
        '@codemirror/state', '@codemirror/view', '@lezer/common', '@lezer/highlight', '@lezer/lr',
        '@marijn/find-cluster-break', 'crelt', 'style-mod', 'w3c-keyname']) {
        const file = `${name.split('/').at(-1)}-${pins.get(name).version}.tgz`;
        const archive = join(archives, name.replace('/', '__'), file);
        assert.ok(existsSync(archive), `missing local archive: ${archive}`);
    }
    const root = dirname(install('@codemirror/legacy-modes').path);
    const {erlang} = await import(pathToFileURL(join(root, 'mode', 'erlang.js')));
    const {StringStream} = await load('@codemirror/streamparser');
    const {EditorState} = await load('@codemirror/state');
    const {StreamLanguage, getIndentation, indentUnit} = await load('@codemirror/language');
    const language = StreamLanguage.define(erlang);
    const widths = state => Array.from({length: state.doc.lines}, (_, i) =>
        getIndentation(state, state.doc.line(i + 1).from));

    const snapshots = new Map();
    for (const [id, source, tabSize = 4, unit = 2] of cases) {
        const state = EditorState.create({doc: source, extensions: [
            language, EditorState.tabSize.of(tabSize), indentUnit.of(' '.repeat(unit)),
        ]});
        const columns = widths(state);
        const raw = erlang.startState(unit);
        const tokens = [], indents = [];
        const segments = source.split(/(\r?\n)/);
        let offset = 0;
        for (let i = 0; i < segments.length; i += 2) {
            const line = segments[i];
            const width = columns[i / 2];
            assert.equal(width, erlang.indent(raw, line.trimStart(), {unit}), `${id} line ${i / 2 + 1}`);
            indents.push([offset, width]);
            const stream = new StringStream(line, tabSize, unit);
            if (!line) erlang.blankLine?.(raw, unit);
            while (!stream.eol()) {
                stream.start = stream.pos;
                const style = erlang.token(stream, raw) ?? null;
                assert.ok(stream.start < stream.pos && stream.pos <= line.length, id);
                const text = stream.current();
                assert.equal(text, text.toWellFormed(), `${id}: token split a scalar`);
                const start = offset + Buffer.byteLength(line.slice(0, stream.start));
                tokens.push([start, start + Buffer.byteLength(text), style]);
            }
            offset += Buffer.byteLength(line + (segments[i + 1] ?? ''));
        }
        snapshots.set(id, {state, row: {id, source, tabSize, unit, indents, tokens}});
    }

    const bmp = snapshots.get('edit-bmp'), supplementary = snapshots.get('edit-supplementary');
    const from = bmp.state.doc.toString().indexOf('β');
    let state = bmp.state;
    for (const [old, insert, expected] of [['β', '🧪', supplementary], ['🧪', 'β', bmp]]) {
        state = state.update({changes: {from, to: from + old.length, insert}}).state;
        assert.equal(state.doc.toString(), expected.state.doc.toString());
        assert.deepEqual(widths(state), expected.row.indents.map(([, width]) => width), expected.row.id);
    }
    for (const {row} of snapshots.values()) console.log(JSON.stringify(row));
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
