// From the repository root: node crates/parity-tests/tests/fixtures/yaml_flow_recovery_folds.mjs ARCHIVES
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets, projectInput} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'expected the pinned archive directory');
const scratch = mkdtempSync(join(tmpdir(), 'yaml-flow-recovery-folds-'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {yamlLanguage, yamlFrontmatter} = await load('@codemirror/lang-yaml');
    const {EditorState} = await load('@codemirror/state');
    const {ensureSyntaxTree, foldable} = await load('@codemirror/language');

    function folds(state, source) {
        const {units, byteAt} = projectedOffsets(source);
        assert.equal(state.doc.length, units);
        assert.equal(ensureSyntaxTree(state, units, 10000)?.length, units);
        return Array.from({length: state.doc.lines}, (_, i) => {
            const {from, to} = state.doc.line(i + 1);
            const fold = foldable(state, from, to);
            return [byteAt(from), byteAt(to), fold && [byteAt(fold.from), byteAt(fold.to)]];
        });
    }

    for (const [mode, prefix, suffix, tokens] of [
        ['standalone', '[\r  😀,\r\n  ', '\r\n', ['}', '', ']', '@']],
        ['frontmatter', '---\r\ntitle: 舟😀\r---\r\n{\r  名: 😀,\r\n  ', '\r\n', [']', '}', '@']],
        ['standalone', '[', '\r\n', ['@']],
        ['standalone', '[\r  😀,\r\n  ', '\r  ]\r\n', ['@']],
    ]) {
        const extension = mode === 'frontmatter' ? yamlFrontmatter({content: yamlLanguage}) : yamlLanguage;
        const create = doc => EditorState.create({doc, extensions: extension});
        const at = projectedOffsets(prefix).units;
        let token = tokens[0];
        let source = prefix + token + suffix;
        let state = create(source);
        console.log(JSON.stringify({mode, source, lines: folds(state, source)}));
        for (const insert of tokens.slice(1)) {
            const {byteAt} = projectedOffsets(source);
            const to = at + token.length;
            const edit = [byteAt(at), byteAt(to), insert];
            const tx = state.update({changes: {from: at, to, insert}});
            state = tx.state;
            source = projectInput(source, tx);
            token = insert;
            const lines = folds(state, source);
            assert.deepEqual(lines, folds(create(source), source));
            console.log(JSON.stringify({mode, source, edit, lines}));
        }
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
