// From the repository root with Node 26 and local SHA-512 pinned archives:
// node crates/parity-tests/tests/fixtures/search_literal_candidates.mjs <archive-root> | diff - crates/parity-tests/tests/fixtures/search_literal_candidates.jsonl
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

const scratch = mkdtempSync(join(tmpdir(), 'search-literal-candidates-'));
try {
    const modules = pinnedModules(resolve(process.argv[2]), scratch);
    const {SearchCursor} = await modules.load('@codemirror/search');
    const {Text} = await modules.load('@codemirror/state');
    for (const [name, version] of [['@codemirror/search', '6.7.3'], ['@codemirror/state', '6.7.6']]) {
        const pin = modules.pins.get(name);
        assert.equal(pin.version, version);
        console.log(JSON.stringify({kind: 'pin', name, version, integrity: pin.integrity}));
    }

    const cases = [
        {id: 'reject an overlapping candidate', before: '🦀', scan: 'aaaaaaa', after: '!',
            query: 'aa', reject: [0, 3], steps: ['next', 'overlap', 'next']},
        {id: 'reject the first normalized unit of a ligature', scan: 'ﬃf ﬃ', query: 'f', reject: [0]},
        {id: 'resume after a candidate that started inside a ligature', scan: 'ﬃxix ix', query: 'ix', reject: [0]},
        {id: 'match crosses into a clipped final fragment', before: 'skip🦀', scan: 'aa\naa', after: '🦀tail\nlast',
            query: 'aa\naa'},
        {id: 'a match ending at LF sees the LF fragment', before: 'skip', scan: 'x\n\nx\n', after: 'tail',
            query: 'x\n', reject: [0]},
        {id: 'clipped buffer starts after an astral scalar', before: '🦀\nzz ', scan: 'KK KK', after: '.',
            query: 'kK', ignoreCase: true, reject: [0]},
        {id: 'raw CR stays in the preceding line fragment', scan: '🦀ab\r\nab\r\n', query: 'ab\r'},
        {id: 'raw CRLF match completes in the LF fragment', before: '🦀ab', scan: '\r\n', after: 'x', query: '\r\n'},
        {id: 'all candidates rejected', scan: 'aaa', query: 'aa', reject: [0, 1]},
        {id: 'empty query visits no candidates', scan: 'a\nb', query: ''},
    ];
    for (const {id, before = '', scan, after = '', query, reject = [], steps = ['next'], ignoreCase = false} of cases) {
        // Text.of with an LF split preserves raw CR, unlike EditorState's default split.
        const doc = before + scan + after;
        const from = before.length, to = from + scan.length;
        const byte = at => Buffer.byteLength(doc.slice(0, at));
        const visits = [], matches = [];
        const cursor = new SearchCursor(Text.of(doc.split('\n')), query, from, to,
            ignoreCase ? s => s.toLowerCase() : undefined, (start, end, buffer, bufferStart) => {
                const accept = !reject.includes(visits.length);
                visits.push([byte(start), byte(end), buffer, byte(bufferStart), accept]);
                return accept;
            });
        for (;;) {
            const step = steps[matches.length] ?? steps.at(-1);
            (step === 'next' ? cursor.next() : cursor.nextOverlapping());
            if (cursor.done) break;
            const {from, to, precise} = cursor.value;
            matches.push([byte(from), byte(to), doc.slice(from, to), precise]);
        }
        console.log(JSON.stringify({kind: 'cursor', id, doc, query, range: [byte(from), byte(to)],
            ignoreCase, reject, steps, visits, matches}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
