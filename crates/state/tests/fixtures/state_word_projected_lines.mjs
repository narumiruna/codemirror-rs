// From the repository root: node crates/state/tests/fixtures/state_word_projected_lines.mjs ARCHIVE_ROOT
import assert from 'node:assert/strict';
import {mkdtempSync, realpathSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const archives = resolve(process.argv[2]);
realpathSync(join(archives, '@codemirror__state', 'state-6.7.6.tgz'));
realpathSync(join(archives, '@marijn__find-cluster-break', 'find-cluster-break-1.0.4.tgz'));
const root = mkdtempSync(join(realpathSync(tmpdir()), 'state-word-projected-lines-'));
try {
    const {EditorState} = await pinnedModules(archives, root).load('@codemirror/state');
    for (const [id, source, separator] of [
        ['joiner-before-cr', 'a\u200db\u200d\rcd', null],
        ['joiner-after-cr', 'é\r\u200d𐐀z', null],
        ['mixed-line-endings', 'é\u200d\r#b\u200d\r\nc\nd', null],
        ['explicit-lf', 'a\u200db\u200d\rcd\nx', '\n'],
        ['empty-separator', 'a\u200d\rbc', ''],
    ]) {
        const extensions = [EditorState.languageData.of(() => [{wordChars: '#'}])];
        if (separator !== null) extensions.push(EditorState.lineSeparator.of(separator));
        const state = EditorState.create({doc: source, extensions});
        const positions = new Map([[0, 0]]);
        let unit = 0, byte = 0;
        for (const ch of source.match(/\r\n|[^]/gu) ?? []) {
            unit += ch === '\r\n' && !separator ? 1 : ch.length;
            byte += Buffer.byteLength(ch);
            positions.set(unit, byte);
        }
        assert.equal(state.doc.length, unit);
        const words = [...positions].map(([unit, byte]) => {
            const word = state.wordAt(unit);
            if (!word) return [byte, null];
            assert.ok(positions.has(word.from) && positions.has(word.to));
            return [byte, [positions.get(word.from), positions.get(word.to)]];
        });
        console.log(JSON.stringify({id, source, separator, words}));
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
