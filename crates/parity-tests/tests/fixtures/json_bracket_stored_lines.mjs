// node crates/parity-tests/tests/fixtures/json_bracket_stored_lines.mjs <archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

const root = mkdtempSync(join(tmpdir(), 'codemirror-json-stored-brackets.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), root);
    const {jsonLanguage} = await load('@codemirror/lang-json');
    const {bracketMatching, matchBrackets} = await load('@codemirror/language');
    const {selectParentSyntax} = await load('@codemirror/commands');
    const {EditorState, Text} = await load('@codemirror/state');
    const {ViewPlugin} = await load('@codemirror/view');
    const separator = '||';
    for (const [name, lines, options, probe, parentProbe] of [
        ['content CR ends a stored line', [' \t\r', '{"é🐙": 0}'], {brackets: '\t\r'}, [1, 2, 3]],
        ['content CRLF is part of one stored line', ['[  \t\r\n   ]', ' '], {brackets: '\t\r'}, [3, 4, 5]],
        ['content CRLF takes two units at a cutoff', ['["(x",', '\r\n', '")"]'], {maxScanDistance: 7}, [2]],
        ['content CRLF takes two units at the exact limit', ['["(x",', '\r\n', '")"]'], {maxScanDistance: 8}, [2]],
        ['parent syntax at a stored line end', ['[', ' 42\r', ']'], {}, [5, 6, 7], 6],
    ]) {
        const matching = bracketMatching(options);
        const plugin = matching.flat(Infinity).find(extension => extension instanceof ViewPlugin);
        const doc = Text.of(lines), source = doc.toString();
        const byte = pos => Buffer.byteLength(source.slice(0, pos));
        const extensions = [jsonLanguage, matching, EditorState.lineSeparator.of(separator)];
        const state = EditorState.create({doc, extensions});
        const mark = ([range, matched]) => [byte(range.from), byte(range.to), matched];
        const checks = probe.map(pos => {
            const marks = [];
            const at = state.update({selection: {anchor: pos}}).state;
            for (const it = plugin.create({state: at}).decorations.iter(); it.value; it.next()) {
                marks.push(mark([it, it.value.spec.class === 'cm-matchingBracket']));
            }
            const directions = [-1, 1].map(dir => {
                const hit = matchBrackets(state, pos, dir, options);
                return hit ? [mark([hit.start, hit.matched]), hit.end ? mark([hit.end, hit.matched]) : null] : null;
            });
            return [byte(pos), marks, directions];
        });
        let parent = null;
        if (parentProbe != null) {
            const at = state.update({selection: {anchor: parentProbe}}).state;
            assert(selectParentSyntax({state: at, dispatch(tr) {
                const {anchor, head, undirectional} = tr.newSelection.main;
                parent = [byte(parentProbe), byte(anchor), byte(head), undirectional];
            }}));
        }
        console.log(JSON.stringify({name, separator, lines, options, checks, parent}));
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
