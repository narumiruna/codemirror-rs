// Run with Node and the directory of SHA-512-pinned npm archives.
import assert from 'node:assert/strict';
import {mkdtempSync, realpathSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'usage: node close_bracket_skip_tracking.mjs ARCHIVES');
const scratch = mkdtempSync(join(realpathSync(tmpdir()), 'close-bracket-skip.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {EditorState} = await load('@codemirror/state');
    const {closeBrackets, insertBracket} = await load('@codemirror/autocomplete');
    const {python} = await load('@codemirror/lang-python');
    for (const [config, source, head, open, close, count, before] of [
        ['angle', 'é,', 1, '<', '>', 1, ','],
        ['wide', 'é,', 1, '［', '］', 1, ','],
        ['symmetric', 'é ', 2, '`', '`', 1],
        ['astral', 'é,', 1, '🙈', '🙉', 1, ','],
        ['python', 'é = r', 5, '"', '"', 3],
    ]) {
        const extensions = [closeBrackets(), config === 'python' ? python() :
            EditorState.languageData.of(() => [{closeBrackets: {brackets: [open], before}}])];
        let state = EditorState.create({doc: source, selection: {anchor: head}, extensions});
        const steps = [];
        const input = key => {
            const tr = insertBracket(state, key);
            state = (tr ?? state.update(state.replaceSelection(key))).state;
            const text = state.doc.toString();
            steps.push({key, custom: Boolean(tr), text, head: projectedOffsets(text).byteAt(state.selection.main.head)});
        };
        for (let i = 0; i < count; i++) input(open);
        const returnHead = state.selection.main.head;
        const returnByte = projectedOffsets(state.doc.toString()).byteAt(returnHead);
        input(close);
        state = state.update({selection: {anchor: returnHead}}).state;
        steps.push({move: returnByte});
        input(close);
        console.log(JSON.stringify({config, source, head: projectedOffsets(source).byteAt(head), steps}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
