// node crates/parity-tests/tests/fixtures/json_viewport_fold_frontier.mjs <archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';
import {projectedOffsets} from './editor_line_offsets.mjs';

const scratch = mkdtempSync(join(tmpdir(), 'cm-json-viewport-fold-frontier.'));
try {
    const {load} = pinnedModules(process.argv[2], scratch);
    const {EditorState} = await load('@codemirror/state');
    const {ensureSyntaxTree, foldable, foldInside, foldNodeProp, syntaxTree} = await load('@codemirror/language');
    const {jsonLanguage} = await load('@codemirror/lang-json');
    Date.now = () => 4_000_000;
    const opener = '\n  {"💡":\n  [\n    1';
    for (const [name, separator, tail, innerEnd] of [
        ['literal CR before stored LF, 52 units', '\n', '},\r\n', 2953],
        ['literal CR before stored LF, 51 units', '\n', '},\r\n', 2954],
        ['literal CR before stored LF, 50 units', '\n', '},\r\n', 2955],
        ['default raw CRLF, 51 units', null, '},\r\n', 2954],
        ['default raw CRLF, 50 units', null, '},\r\n', 2955],
        ['literal CRLF inside a stored line, 51 units', '::', '},\r\n', 2954],
    ]) {
        const padding = innerEnd - 1 - opener.length;
        const prefix = '[' + ' '.repeat(padding) + (separator === '::' ? opener.replaceAll('\n', '::') : opener);
        // A token spanning the requested cutoff gives a stable tree end. Its
        // supplementary scalar checks that the frontier uses UTF-16, not bytes.
        const fill = 3005 - innerEnd - tail.length + Number(separator === null) - 4;
        const source = prefix + tail + '"🌿' + 'a'.repeat(fill) + '",' + '0,'.repeat(100) + '1]';
        for (const configured of [false, true]) {
            const calls = [];
            const language = configured ? jsonLanguage.configure({props: [foldNodeProp.add({
                Array(node) {
                    calls.push([node.from, node.to]);
                    return foldInside(node);
                },
            })]}) : jsonLanguage;
            let state = EditorState.create({doc: source, extensions: [language, separator ? EditorState.lineSeparator.of(separator) : []]});
            const native = state.doc.toString();
            const {byteAt} = separator ? {byteAt: at => Buffer.byteLength(native.slice(0, at))} : projectedOffsets(source);
            const range = r => r ? [byteAt(r.from), byteAt(r.to)] : null;
            const line = state.doc.line(3);
            function capture() {
                calls.length = 0;
                const tree = syntaxTree(state);
                const inner = tree.resolveInner(line.to, -1);
                assert(tree.length > line.to);
                const fold = range(foldable(state, line.from, line.to));
                const array = inner.name === '[' ? inner.parent : inner;
                assert.equal(array.name, 'Array');
                assert(array.lastChild.type.isError && array.lastChild.to === array.to);
                return {rootEnd: byteAt(tree.length), tailUnits: tree.length - array.to,
                    fold, calls: calls.map(([from, to]) => [byteAt(from), byteAt(to)])};
            }
            const partial = capture();
            assert(partial.tailUnits >= 50 && partial.tailUnits <= 52);
            assert.equal(Boolean(partial.fold), partial.tailUnits > 50);
            assert(ensureSyntaxTree(state, state.doc.length, 100));
            state = state.update({}).state;
            assert.equal(syntaxTree(state).length, state.doc.length);
            const complete = capture();
            assert(complete.fold);
            console.log(JSON.stringify({name, separator, padding, tail, fill, configured, line: range(line), partial, complete}));
        }
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
