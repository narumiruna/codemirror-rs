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
    const {parser} = await load('@lezer/json');
    const lint = jsonParseLinter();
    for (const [name, source, separator] of [
        ['default mixed breaks', ' \r\n["😀"\r 2\n]', null],
        ['custom separator', '["😀":: 2]', '::'],
        ['literal CR adjacent to a configured break', '["😀"\r:: 2]', '::'],
        ['two literal CRs adjacent to a configured break', '["😀"\r\r:: 2]', '::'],
        ['literal CR in error context', '[\r!]', '::'],
        ['unmatched LF inside a string', '["a\nb"::2]', '::'],
        ['unmatched CRLF inside a string', '["a\r\nb"::2]', '::'],
        ['configured LF with literal CR', '["😀"\r\n 2]', '\n'],
        ['configured CRLF', '["😀"\r\n 2]', '\r\n'],
        ['configured lone CR', '["😀"\r 2]', '\r'],
        ['supplementary separator', '{"😀"✂️ 2}', '✂️'],
        ['LF after multibyte separator inside an error snippet', '["😀"✂️, !]', '✂️'],
        ['valid JSON with literal whitespace', '::[1\r,:: 2]', '::'],
    ]) {
        const state = EditorState.create({doc: source, extensions: separator ? EditorState.lineSeparator.of(separator) : []});
        const native = state.doc.toString();
        const offsets = new Map([[0, 0]]);
        let units = 0, bytes = 0;
        for (const scalar of native) {
            units += scalar.length;
            bytes += Buffer.byteLength(scalar);
            offsets.set(units, bytes);
        }
        const convert = pos => {
            assert(offsets.has(pos), `non-scalar endpoint ${pos}`);
            return offsets.get(pos);
        };
        const diagnostics = lint({state}).map(d => [convert(d.from), convert(d.to), d.severity, d.message.toWellFormed()]);
        const tree = [];
        parser.parse(native).iterate({enter: node => {
            tree.push([node.name, convert(node.from), convert(node.to)]);
        }});
        console.log(JSON.stringify({name, source, separator, native, diagnostics, tree}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
