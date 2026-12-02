// node crates/parity-tests/tests/fixtures/lezer_fold_query.mjs <archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

const root = mkdtempSync(join(tmpdir(), 'codemirror-lezer-folds.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), root);
    const {lezerLanguage} = await load('@codemirror/lang-lezer');
    const {forceParsing, foldable, syntaxTree} = await load('@codemirror/language');
    const {EditorState} = await load('@codemirror/state');
    for (const [name, source] of [
        ['nested inline rule', '@top P { Inner {\r\n  "a"\r\n} "b"\r\n}'],
        ['nested inline rule after Unicode', '/* é🦀 */ @top P { Inner {\r\n  "a"\r\n} "b"\r\n}'],
        ['unfinished inline rule', '@top P { Inner {\n  "a"\n'],
        ['empty inline rule', '@top P { Inner {}\n  "a"\n}'],
        ['nested token body', '@tokens { Word { "😀"\r\n    "x"\r  }\r}'],
    ]) {
        const {byteAt} = projectedOffsets(source);
        const view = {state: EditorState.create({doc: source, extensions: lezerLanguage}),
            dispatch(spec) { this.state = this.state.update(spec).state; }};
        assert(forceParsing(view, view.state.doc.length, 5000));
        assert.equal(syntaxTree(view.state).length, view.state.doc.length);
        const doc = view.state.doc.toString();
        const outer = doc.indexOf('{'), inner = doc.indexOf('{', outer + 1);
        const queries = [
            [0, view.state.doc.line(1).to],
            [outer, inner + 1],
            [outer + 1, inner + 1],
            [inner + 1, inner + 1],
            [outer + 1, inner],
            [outer + 1, view.state.doc.line(1).to],
        ].map(([from, to]) => {
            const result = foldable(view.state, from, to);
            return [[byteAt(from), byteAt(to)], result ? [byteAt(result.from), byteAt(result.to)] : null];
        });
        console.log(JSON.stringify({name, source, queries}));
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
