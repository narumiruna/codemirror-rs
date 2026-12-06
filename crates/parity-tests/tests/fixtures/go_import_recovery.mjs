// node go_import_recovery.mjs <local-archive-root> > go_import_recovery.jsonl
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local npm archives');
const scratch = mkdtempSync(join(tmpdir(), 'go-import-recovery-'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch, {offline: true});
    const {parser} = await load('@lezer/go');
    const {go} = await load('@codemirror/lang-go');
    const {EditorState, Text} = await load('@codemirror/state');
    const {ensureSyntaxTree} = await load('@codemirror/language');
    const strict = parser.configure({strict: true});
    const units = source => Array.from({length: source.length}, (_, index) => source.charCodeAt(index));
    function rows(tree) {
        const out = [];
        let depth = 0;
        tree.iterate({
            enter(node) { out.push([depth++, node.type.id, node.from, node.to]); },
            leave() { depth--; },
        });
        return out;
    }
    // Coverage oracle index 1473, including the lone UTF-16 unit in the tail.
    const source = 'package p\nimport (\n x "y"§ . "z"\n _ "a"\n)\nvar a = 0x2p4\nconst b = `a\r\n\ud800b`\n';
    for (const [name, input] of [
        ['coverage witness', source],
        ['unrecognized unit instead of an identifier', source.replace('§', '\ud800')],
        ['short import group with a different identifier', 'import (\n a "one"β . "two"\n)\n'],
        ['explicit separators', 'import (\n a "one";β "two"\n . "three"\n)\n'],
    ]) {
        const lines = input.split('\n');
        const state = EditorState.create({
            doc: Text.of(lines),
            extensions: [go(), EditorState.lineSeparator.of('::')],
        });
        const attached = ensureSyntaxTree(state, state.doc.length, 1000);
        const raw = parser.parse(input);
        assert.equal(attached.length, raw.length);
        assert.deepEqual(rows(attached), rows(raw));
        let offset = null;
        try {
            strict.parse(input);
        } catch (error) {
            assert(error instanceof SyntaxError);
            const match = /^No parse at (\d+)$/.exec(error.message);
            assert(match, error.message);
            offset = Number(match[1]);
        }
        console.log(JSON.stringify({name, units: units(input), rows: rows(raw), offset}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
