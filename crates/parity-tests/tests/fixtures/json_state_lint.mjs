// node json_state_lint.mjs <archive-root> > json_state_lint.jsonl
import assert from 'node:assert/strict';
import {mkdtempSync, realpathSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

const scratch = mkdtempSync(join(realpathSync(tmpdir()), 'codemirror-json-state-lint.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {EditorState} = await load('@codemirror/state');
    const {jsonParseLinter} = await load('@codemirror/lang-json');
    const lint = jsonParseLinter();
    for (const [name, source, separator] of [
        ['default mixed breaks', ' \r\n["😀"\r 2\n]', null],
        ['custom separator', '["😀":: 2]', '::'],
        ['literal CR adjacent to a configured break', '["😀"\r:: 2]', '::'],
        ['two literal CRs adjacent to a configured break', '["😀"\r\r:: 2]', '::'],
        ['literal CR in error context', '[\r!]', '::'],
        ['configured LF with literal CR', '["😀"\r\n 2]', '\n'],
        ['configured CRLF', '["😀"\r\n 2]', '\r\n'],
        ['configured lone CR', '["😀"\r 2]', '\r'],
        ['supplementary separator', '{"😀"✂️ 2}', '✂️'],
        ['LF after multibyte separator inside an error snippet', '["😀"✂️, !]', '✂️'],
        ['valid JSON with literal whitespace', '::[1\r,:: 2]', '::'],
    ]) {
        const state = EditorState.create({doc: source, extensions: separator ? EditorState.lineSeparator.of(separator) : []});
        // Native Text uses LF for normalized separators. An extra CR before
        // the LF prevents a literal trailing CR becoming the separator itself.
        let bytes = 0;
        const offsets = new Map([[0, 0]]);
        let native = '';
        for (let line = 1; line <= state.doc.lines; line++) {
            const {text, from, to} = state.doc.line(line);
            let units = from;
            for (const scalar of text) {
                units += scalar.length;
                bytes += Buffer.byteLength(scalar);
                offsets.set(units, bytes);
            }
            native += text;
            if (line < state.doc.lines) {
                const ending = text.endsWith('\r') ? '\r\n' : '\n';
                native += ending;
                bytes += ending.length;
                offsets.set(to + 1, bytes);
            }
        }
        const convert = pos => {
            assert(offsets.has(pos), `non-scalar endpoint ${pos}`);
            return offsets.get(pos);
        };
        const diagnostics = lint({state}).map(d => [convert(d.from), convert(d.to), d.severity, d.message.toWellFormed()]);
        console.log(JSON.stringify({name, source, separator, native, diagnostics}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
