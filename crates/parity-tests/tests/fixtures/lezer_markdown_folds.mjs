// node crates/parity-tests/tests/fixtures/lezer_markdown_folds.mjs <offline-archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets, projectInput} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local npm archives');
const scratch = mkdtempSync(join(tmpdir(), 'lezer-markdown-folds.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch, {offline: true});
    const {markdown} = await load('@codemirror/lang-markdown');
    const {lezerLanguage} = await load('@codemirror/lang-lezer');
    const {foldable, forceParsing} = await load('@codemirror/language');
    const {EditorState} = await load('@codemirror/state');

    function capture(view, source) {
        assert(forceParsing(view, view.state.doc.length, 5000));
        const {state} = view, {byteAt} = projectedOffsets(source);
        const bounds = ({from, to}) => [byteAt(from), byteAt(to)];
        const lines = Array.from({length: state.doc.lines}, (_, i) => {
            const line = state.doc.line(i + 1), fold = foldable(state, line.from, line.to);
            return [bounds(line), fold ? bounds(fold) : null];
        });
        return {regions: lezerLanguage.findRegions(state).map(bounds), lines};
    }

    for (const [name, source, mode] of [
        ['named body, CRLF and Unicode', '# 😀\r\n\r\n```lezer sample\r\n@top Main {\r\n  Word\r\n}\r\n```', 'named'],
        ['quoted tokens body', '> ```lezer\n> @tokens {\n>   Word { "é" }\n> }\n> ```', 'named'],
        ['unnamed default skip body', '```\n@skip {\n  space\n}\n```', 'default'],
        ['named precedence body', '```lezer\n@precedence {\n  times @left\n}\n```', 'named'],
        ['unmatched fence', '```other\n@top Main {\n  Word\n}\n```', 'named'],
    ]) {
        const extensions = markdown(mode === 'default' ? {defaultCodeLanguage: lezerLanguage} : {
            codeLanguages: name => name === 'lezer' ? lezerLanguage : null,
        });
        const view = {state: EditorState.create({doc: source, extensions}),
            dispatch(spec) { this.state = spec.state ?? this.state.update(spec).state; }};
        const before = capture(view, source);
        let edit;
        if (name.startsWith('named body')) {
            const doc = view.state.doc.toString(), from = doc.indexOf('{') + 1, to = doc.indexOf('}');
            const insert = ' Word ', tr = view.state.update({changes: {from, to, insert}});
            const {byteAt} = projectedOffsets(source);
            const edited = projectInput(source, tr);
            const retained = view.state;
            view.dispatch(tr);
            edit = {change: [byteAt(from), byteAt(to), insert], source: edited, ...capture(view, edited)};
            assert.deepEqual(capture({state: retained, dispatch: view.dispatch}, source), before);
        }
        console.log(JSON.stringify({name, source, mode, ...before, edit}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
