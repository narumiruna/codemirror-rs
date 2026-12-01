// Run with Node 22.14+ and the directory of SHA-512-pinned npm archives, with curl blocked on PATH.
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

const scratch = mkdtempSync(join(tmpdir(), 'search-literal-normalizers-'));
try {
    const modules = pinnedModules(resolve(process.argv[2]), scratch);
    const {SearchCursor} = await modules.load('@codemirror/search');
    const {Text} = await modules.load('@codemirror/state');
    for (const [name, version] of [['@codemirror/search', '6.7.3'], ['@codemirror/state', '6.7.6']]) {
        const pin = modules.pins.get(name);
        assert.equal(pin.version, version);
        console.log(JSON.stringify({kind: 'pin', name, version, integrity: pin.integrity}));
    }

    const normalizers = {
        remove: text => text.replaceAll('ß', '').replaceAll('\u0301', ''),
        append: text => text.replaceAll('ß', 'ßs'),
        expand: text => text.replaceAll('ß', 'ss'),
        astral: text => text.replaceAll('🦀', '🦁x'),
        upper: text => text.toUpperCase(),
        trim: text => text.trim(),
        sigma: text => text.replaceAll('!', 'ΟΣ'),
    };
    for (const row of [
        {id: 'NFKD before callback', doc: 'ﬃ café🦀cafe\u0301', query: 'café', normalize: 'remove'},
        {id: 'removed scalar between matching units', doc: 'aßb ab', query: 'ab', normalize: 'remove'},
        {id: 'empty normalized query yields no candidates', doc: 'ß s ß', query: 'ß', normalize: 'remove'},
        {id: 'intact prefix advances the source start', doc: 'aßb', query: 'sb', normalize: 'append'},
        {id: 'suffix inserted after an intact scalar', doc: 'aßb', query: 's', normalize: 'append'},
        {id: 'changed prefix makes suffix imprecise', doc: 'aßb', query: 'sb', normalize: 'expand'},
        {id: 'accepted match consumes the whole source scalar', doc: 'ßsß', query: 's', normalize: 'expand', overlapping: true},
        {id: 'rejection retries another unit of the same scalar', doc: 'ßs', query: 's', normalize: 'expand', reject: [0]},
        {id: 'outward rounding of a start inside a surrogate pair', doc: '🦀x', query: 'x', normalize: 'astral'},
        {id: 'overlap survives rejection', doc: '🦀aAaA', query: 'aa', normalize: 'upper', reject: [4], overlapping: true},
        {id: 'candidate retains the clipped completing fragment', doc: '🦀za\r\naaAx', query: 'a\r\naa', normalize: 'upper', from: 3, to: 8},
        {id: 'query normalizes as a string, not per scalar', doc: '🦀a b a\tb', query: ' a b ', normalize: 'trim'},
        {id: 'optional lowercasing runs after the custom transform', doc: 'ΟΣ ! ος', query: '!', normalize: 'sigma', ignoreCase: true},
    ]) {
        const {doc, query, from = 0, to = doc.length, reject = [], ignoreCase = false} = row;
        const normalizations = [];
        const candidates = [];
        // Rust reports whole UTF-8 scalars. Round an upstream start that
        // lands between surrogate halves back to the start of its scalar.
        const byte = pos => Buffer.byteLength(doc.slice(0, /[\uDC00-\uDFFF]/.test(doc[pos]) ? pos - 1 : pos));
        const cursor = new SearchCursor(Text.of(doc.split('\n')), query, from, to, input => {
            normalizations.push(input);
            const mapped = normalizers[row.normalize](input);
            return ignoreCase ? mapped.toLowerCase() : mapped;
        }, (start, end, buffer, bufferStart) => {
            candidates.push([byte(start), byte(end), buffer, byte(bufferStart)]);
            return !reject.includes(byte(start));
        });
        const hits = [];
        for (;;) {
            // The pinned cursor scans the document even with an empty query.
            cursor[row.overlapping ? 'nextOverlapping' : 'next']();
            if (cursor.done) break;
            const {from, to, precise} = cursor.value;
            hits.push([byte(from), byte(to), precise]);
        }
        console.log(JSON.stringify({...row, scan: [byte(from), byte(to)], hits, candidates, normalizations}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
