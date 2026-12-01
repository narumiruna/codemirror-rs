// Run with Node and a directory of SHA-512-pinned npm archives.
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets} from '../../../parity-tests/tests/fixtures/editor_line_offsets.mjs';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'usage: node rust_plain_bracket_terms.mjs <archive directory>');
const scratch = mkdtempSync(join(tmpdir(), 'rust-plain-bracket-terms.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {rustLanguage} = await load('@codemirror/lang-rust');
    const {EditorState} = await load('@codemirror/state');
    const {matchBrackets, syntaxTree} = await load('@codemirror/language');
    const language = rustLanguage.configure({strict: true});
    const acrossLines = '// 🦀\r\nfn λ() {\r\n  let x = 1 §+ 2\r\n    §- 3;\r\n}';
    for (const [name, marked, brackets, maxScanDistance] of [
        ['same term across distinct nodes', acrossLines, '+-', 10000],
        ['same term beyond scan limit', acrossLines, '+-', 1],
        ['ignore intervening unary op', 'fn f() { let x = 0 §+ ( §-1) §- 2; }', '+-', 10000],
        ['same name but distinct arith terms', 'fn f() { let x = 1 §+ 2 §* 3; }', '+*', 10000],
    ]) {
        const parts = marked.split('§'), source = parts.join('');
        const {byteAt} = projectedOffsets(source);
        const state = EditorState.create({doc: source, extensions: language});
        const options = {brackets, maxScanDistance};
        const range = ({from, to}) => [byteAt(from), byteAt(to)];
        let pos = 0;
        const checks = parts.slice(0, -1).map((part, i) => {
            pos += projectedOffsets(part).units;
            const dir = brackets.indexOf(parts[i + 1][0]) === 0 ? 1 : -1;
            const at = pos + (dir < 0 ? 1 : 0);
            const node = syntaxTree(state).resolveInner(at, dir);
            assert.equal(node.name, 'ArithOp');
            const hit = matchBrackets(state, at, dir, options);
            return [byteAt(at), dir, node.type.id, hit ? [range(hit.start), hit.end ? range(hit.end) : null, hit.matched] : null];
        });
        console.log(JSON.stringify({name, source, brackets, maxScanDistance, checks}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
