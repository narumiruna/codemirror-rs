// Replay with Node and the directory of SHA-512-pinned npm archives.
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide the directory of local npm archives');
const scratch = mkdtempSync(join(tmpdir(), 'configured-completion-sources.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {EditorState, Text} = await load('@codemirror/state');
    const {CompletionContext, completeFromList} = await load('@codemirror/autocomplete');
    const labels = ['x\ry', 'xq'];
    const options = [{label: 'xWord', type: 'keyword', apply: 'answer'}, {label: 'xOther', boost: 4}];
    const direct = context => ({from: context.pos, options: [{label: 'callable', type: 'text'}]});
    const empty = () => null;
    const alternatives = [options, empty, direct, labels];
    const lists = new Map();
    const readSource = value => {
        if (!Array.isArray(value)) return value;
        if (!lists.has(value)) lists.set(value, completeFromList(value));
        return lists.get(value);
    };
    for (const [name, source, explicit, separator, values] of [
        ['implicit on default lines', 'x\ry', false, null, [labels]],
        ['implicit with a literal CR', 'x\ry', false, '||', [labels]],
        ['explicit on default lines', 'x\ry', true, null, [labels]],
        ['explicit with a literal CR', 'x\ry', true, '||', [labels]],
        ['explicit after CRLF', 'x\r\ny', true, '||', [labels]],
        ['mixed values', '😀x', true, null, alternatives],
        ['mixed values reversed', '😀x', true, null, alternatives.slice().reverse()],
        ['no values', 'x', true, null, []],
    ]) {
        const doc = separator === null ? source : Text.of(source.split(/\r?\n/));
        const state = EditorState.create({doc, extensions: [
            EditorState.languageData.of((_state, _at, side) => side === -1 ? values.map(autocomplete => ({autocomplete})) : []),
            separator === null ? [] : EditorState.lineSeparator.of(separator),
        ]});
        const {units, byteAt} = projectedOffsets(source);
        const context = new CompletionContext(state, units, explicit);
        assert.deepEqual(state.languageDataAt('autocomplete', units), values);
        const results = state.languageDataAt('autocomplete', units).map(value => {
            const result = readSource(value)(context);
            return result ? {from: byteAt(result.from), to: result.to == null ? null : byteAt(result.to),
                options: result.options.map(({label, type, apply, boost}) => [label, type ?? null, apply ?? null, boost ?? 0])} : null;
        });
        const match = context.matchBefore(/x\ry/);
        console.log(JSON.stringify({name, source, explicit, separator, results, match: match &&
            [byteAt(match.from), byteAt(match.to), match.text]}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
