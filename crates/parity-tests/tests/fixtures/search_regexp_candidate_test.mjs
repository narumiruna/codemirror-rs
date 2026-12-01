// From the repository root (Node 26, using local SHA-512-pinned npm archives):
// node crates/parity-tests/tests/fixtures/search_regexp_candidate_test.mjs <archive-root> | diff - crates/parity-tests/tests/fixtures/search_regexp_candidate_test.jsonl
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

const scratch = mkdtempSync(join(tmpdir(), 'search-regexp-candidate-test-'));
try {
    const modules = pinnedModules(resolve(process.argv[2]), scratch);
    const {RegExpCursor} = await modules.load('@codemirror/search');
    const {Text} = await modules.load('@codemirror/state');
    const {name, version, integrity} = modules.pins.get('@codemirror/search');
    assert.equal(version, '6.7.3');
    console.log(JSON.stringify({kind: 'pin', name, version, integrity}));
    const cases = [
        {id: 'rejecting a match does not retry an overlap', doc: '🦀 pre ababa aba abZ\nstop',
            pattern: '(a)(b)(a)?', from: 7, to: 20, reject: [0]},
        {id: 'line-end empty match is skipped only after an accepted match',
            doc: 'a\na\n', pattern: 'a|$', reject: [1, 2]},
        {id: 'multiline input is clipped and captures keep their original case',
            doc: '🦀 x a\nB / a\tb / A\n? tail', pattern: '(a)(\\s)(B)?',
            from: 4, to: 22, ignoreCase: true, reject: [0]},
        {id: 'lookbehind captures can start before a linewise search range',
            doc: 'é🦀ab 🦀ac 🦀ab', pattern: '(?<=(🦀a))([bc])', from: 4, reject: [1]},
    ];
    for (const {id, doc, pattern, reject, ignoreCase = false, from = 0, to = doc.length} of cases) {
        const byte = pos => Buffer.byteLength(doc.slice(0, pos));
        const visits = [];
        const cursor = new RegExpCursor(Text.of(doc.split('\n')), pattern, {ignoreCase, test(from, to, match) {
            const accepted = !reject.includes(visits.length);
            const inputStart = from - match.index;
            assert.equal(match.input, doc.slice(inputStart, inputStart + match.input.length));
            visits.push([byte(from), byte(to), match.input, byte(inputStart), ...match]);
            return accepted;
        }}, from, to);
        const matches = Array.from(cursor, hit => {
            assert.ok(hit.precise);
            return [byte(hit.from), byte(hit.to), ...hit.match];
        });
        console.log(JSON.stringify({kind: 'cursor', id, doc, pattern, ignoreCase, reject,
            range: [byte(from), byte(to)], visits, matches}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
