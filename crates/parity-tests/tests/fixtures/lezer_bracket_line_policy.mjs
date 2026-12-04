// Replay with Node and the directory of SHA-512-pinned npm archives.
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'usage: node lezer_bracket_line_policy.mjs <archive directory>');
const scratch = mkdtempSync(join(tmpdir(), 'lezer-bracket-lines.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {lezerLanguage, lezer} = await load('@codemirror/lang-lezer');
    const {EditorState} = await load('@codemirror/state');
    const {matchBrackets, syntaxTree} = await load('@codemirror/language');
    const support = lezer();
    assert.equal(support.language, lezerLanguage);
    Date.now = () => 0;
    for (const [count, breaks, limits] of [[0, 1, [1, 2, 3]], [1, 2, [2, 3, 4, 5, 6, 7]], [4999, 1, [0]]]) {
        const raw = `R { $[ (${'😀'.repeat(count)}${'\r\n'.repeat(breaks)}) ] }`;
        for (const separator of [null, '\n', '\r\n']) {
            const state = EditorState.create({doc: raw, extensions: [
                support,
                separator ? EditorState.lineSeparator.of(separator) : [],
            ]});
            const doc = state.doc.toString();
            const bytes = [0];
            for (const [part] of raw.matchAll(separator === '\n' ? /[\s\S]/gu : /\r\n|[\s\S]/gu)) {
                const end = bytes.at(-1) + Buffer.byteLength(part);
                if (part.length === 2 && part !== '\r\n') bytes.push(null);
                bytes.push(end);
            }
            assert.equal(bytes.length, doc.length + 1);
            const open = doc.indexOf('('), close = doc.indexOf(')');
            assert.equal(syntaxTree(state).resolveInner(open, 1).name, 'CharSet');
            assert.equal(syntaxTree(state).resolveInner(close, 1).name, 'CharSet');
            const range = (value, at) => value ? [at(value.from), at(value.to)] : null;
            const probes = limits.flatMap(distance => [[open, 1], [close + 1, -1]].map(([pos, dir]) => {
                const match = matchBrackets(state, pos, dir, {maxScanDistance: distance});
                const encode = at => match ? [range(match.start, at), range(match.end, at), match.matched] : null;
                return {distance, dir, unitPos: pos, bytePos: bytes[pos], unitHit: encode(n => n), byteHit: encode(n => bytes[n])};
            }));
            console.log(JSON.stringify({count, breaks, separator, probes}));
        }
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
