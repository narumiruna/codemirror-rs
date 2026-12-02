// node crates/parity-tests/tests/fixtures/lr_service_explicit_text_lines.mjs <archive-root>
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

const root = mkdtempSync(join(tmpdir(), 'codemirror-lr-line-services.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), root);
    const {EditorState} = await load('@codemirror/state');
    const {goLanguage} = await load('@codemirror/lang-go');
    const {foldable} = await load('@codemirror/language');
    const {selectParentSyntax} = await load('@codemirror/commands');
    const separator = '::';
    const source = 'package p::func f() {\r::  // 🐈 content\r::  return::}';
    const state = EditorState.create({doc: source, extensions: [goLanguage, EditorState.lineSeparator.of(separator)]});
    const normalized = state.doc.toString();
    const byteAt = at => Buffer.byteLength(normalized.slice(0, at));
    const line = state.doc.line(2);
    const fold = foldable(state, line.from, line.to);
    const lineData = state.languageDataAt('commentTokens', line.to);
    const cursor = normalized.indexOf('content');
    let selection;
    const handled = selectParentSyntax({
        state: state.update({selection: {anchor: cursor}}).state,
        dispatch(tr) {
            const {from, to} = tr.state.selection.main;
            selection = [byteAt(from), byteAt(to)];
        },
    });
    if (!handled || !fold || !lineData.length) throw new Error('expected fold, language data, and parent selection');
    console.log(JSON.stringify({source, separator, line: [byteAt(line.from), byteAt(line.to)],
        fold: [byteAt(fold.from), byteAt(fold.to)], lineComment: lineData[0].line, cursor: byteAt(cursor), selection}));
} finally {
    rmSync(root, {recursive: true, force: true});
}
