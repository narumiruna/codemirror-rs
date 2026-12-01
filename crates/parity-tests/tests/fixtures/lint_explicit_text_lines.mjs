// node crates/parity-tests/tests/fixtures/lint_explicit_text_lines.mjs <archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

const root = mkdtempSync(join(tmpdir(), 'codemirror-lint-stored-lines.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), root);
    const {EditorState, Text} = await load('@codemirror/state');
    const {lintGutter, linter, setDiagnostics} = await load('@codemirror/lint');
    for (const [name, separator, lines] of [
        ['content CRLF in a stored line', '\r', ['🐙\r\ninside', '', 'second', 'last']],
        ['content LF and CR in a stored line', '\r\n', ['🐙\ninside\rtail', '', 'second\r', 'last']],
        ['content CR before stored LF', '\n', ['🐙\r', '', 'second', 'last']],
        ['parsed custom separator', '||', ['🐙\r\ninside', '', 'second\r', 'last']],
    ]) {
        const gutter = lintGutter();
        const extensions = [gutter, linter(null), EditorState.lineSeparator.of(separator)];
        let state = EditorState.create({doc: Text.of(lines), extensions});
        const inspect = state => {
            const source = state.doc.toString();
            const byteAt = pos => Buffer.byteLength(source.slice(0, pos));
            const diagnostics = [];
            for (let i = 1; i <= state.doc.lines; i++) {
                const line = state.doc.line(i);
                for (const at of new Set([line.from, line.to])) {
                    diagnostics.push({from: at, to: at, severity: 'warning', message: `line ${i}:${at - line.from}`});
                }
            }
            const tr = setDiagnostics(state, diagnostics);
            const markers = [];
            for (const iter = state.update(tr).state.field(gutter[1]).iter(); iter.value; iter.next()) {
                markers.push([byteAt(iter.from), iter.value.diagnostics.map(d => d.message)]);
            }
            return {source, diagnostics: diagnostics.map(d => [byteAt(d.from), d.message]), markers};
        };
        const before = inspect(state);
        const source = lines.join(separator);
        if (name === 'parsed custom separator' || separator === '\r\n') {
            assert.deepEqual(before, inspect(EditorState.create({doc: source, extensions})));
        }
        const line = state.doc.line(3);
        const from = Buffer.byteLength(state.doc.toString().slice(0, line.from));
        const insert = 'new' + separator;
        state = state.update({changes: {from: line.from, insert}}).state;
        console.log(JSON.stringify({name, separator, lines, edit: [from, insert], before, after: inspect(state)}));
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
