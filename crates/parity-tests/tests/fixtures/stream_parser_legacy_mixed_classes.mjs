// node crates/parity-tests/tests/fixtures/stream_parser_legacy_mixed_classes.mjs <archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide the directory of npm archives');
const root = mkdtempSync(join(tmpdir(), 'stream-parser-legacy-classes.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), root);
    const {StringStream} = await load('@codemirror/streamparser');
    const R = String.raw;
    function record(source, flags, inputs, {pos = 0, consume = true, lastIndex = 0} = {}) {
        for (const text of inputs) {
            const regex = new RegExp(source, flags);
            const stream = new StringStream(text, 4, 2);
            stream.pos = pos;
            regex.lastIndex = lastIndex;
            const match = stream.match(regex, consume);
            const result = match && (regex.global ? match : [match.index, ...match]);
            console.log(JSON.stringify({source, flags, text, pos, consume, lastIndex,
                result, end: stream.pos, lastAfter: regex.lastIndex}));
        }
    }

    record(R`^([a-z\s]+)$`, 'i', ['K S', 'K', 'ſ', '\t\u00a0\u2028\ufeff', '\u0085']);
    record(R`^[\w\s]+$`, 'i', ['_S9\t', 'K', 'ſ']);
    record(R`^[^a-z\s]+$`, 'i', ['K', 'S', 'Kſ', '\u00a0', '\u0085']);
    record(R`^[\Wk]+$`, 'i', ['K!', 'Kſ', 'S', '_']);
    record(R`^[^k\D]$`, 'i', ['9', 'K', 'K']);
    record(R`^[^k\S]$`, 'i', ['\ufeff', 'K', 'K']);
    record(R`^[a-z\b\t-\r]+$`, 'i', ['K\b\n\t', 'K', 'ſ']);
    record(R`^(?i:[a-z\s]+)(?-i:[a-z\s]+)$`, '', ['K a', 'K A', 'K a']);
    record(R`^[a-z\s]+$`, 'iu', ['K ſ']);
    record(R`^[a-z\s]+$`, 'iv', ['K ſ']);
    record(R`[a-z\s]+`, 'gi', ['?KK ſS', '?Kſ'], {pos: 1, lastIndex: 99});
    record(R`([a-z\s]+)`, 'iy', ['?K', '?K', '?K '], {pos: 1, consume: false});
    // Annex B treats a range with a class escape as a union of both
    // endpoints and a literal hyphen, not a span of code units.
    record(R`^[0-\s]$`, 'i', ['0', '1', '-', ' ']);
    record(R`^([k-\s]+)$`, 'i', ['K', 'Kk-\u00a0', 'J', '\u0085']);
    record(R`^[^\s-s]$`, 'i', ['ſ', 'S', '-', '\ufeff', 'k']);
    record(R`^[\s-\w]+$`, 'i', ['K', 'ſ', 'i_-9 ', 'ı', '+']);
    record(R`^[\W-k]+$`, 'i', ['K-K', 'S', '_', 'ſ']);
    // Consume both endpoints even when the second is another hyphen. An
    // ordinary range after the fallback still has its usual meaning.
    record(R`^[\s--z]+$`, 'i', [' -Z', 'A', '0']);
    record(R`^[\s-AK-S]+$`, 'i', [' -aKrs', 'C', 'K', 'ſ']);
    record(R`^[\s-\-K-S]+$`, 'i', [' -Krs', 'A', 'K']);
    record(R`^[\s-k]$`, '', ['k', 'K', '-']);
    record(R`^(?i:[\s-K])(?-i:[\s-K])$`, '', ['kK', 'kk', 'KK', '-K']);
    record(R`[k-\s]+`, 'gi', ['?KK --ſk', '?Kſ'], {pos: 1, lastIndex: 99});
    record(R`([\w-\s]+)`, 'iy', ['?K', '?K-', '?ſ'], {pos: 1, consume: false});
} finally {
    rmSync(root, {recursive: true, force: true});
}
