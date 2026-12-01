// Run with Node 26.10.0 and pass the directory of npm archives:
// node crates/parity-tests/tests/fixtures/stream_parser_folded_set_operations.mjs <archive-root> \
//   > crates/parity-tests/tests/fixtures/stream_parser_folded_set_operations.jsonl
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.version, 'v26.10.0');
assert.equal(process.versions.v8, '14.6.202.34-node.34');
assert.equal(process.argv.length, 3, 'provide the directory of npm archives');
const root = mkdtempSync(join(tmpdir(), 'stream-parser-folded-sets.'));
try {
    const {load, pins} = pinnedModules(resolve(process.argv[2]), root);
    assert.equal(pins.get('@codemirror/streamparser').version, '6.0.0');
    const {StringStream} = await load('@codemirror/streamparser');
    const R = String.raw;
    const units = text => Array.from({length: text.length}, (_, index) => text.charCodeAt(index));
    const capture = text => text === undefined ? null : units(text);
    const entries = object => Object.entries(object ?? {});
    function record(source, texts, {flags = 'div', pos = 0, consume = true, lastIndex = 0} = {}) {
        for (const text of texts) {
            const row = {source, flags, text: units(text), pos, consume, lastIndex};
            let regex;
            try {
                regex = new RegExp(source, flags);
            } catch (error) {
                if (!(error instanceof SyntaxError)) throw error;
                console.log(JSON.stringify({...row, invalid: true}));
                continue;
            }
            const stream = new StringStream(text, 4, 2);
            stream.pos = pos;
            regex.lastIndex = lastIndex;
            const match = stream.match(regex, consume);
            const result = match === null ? null : regex.global ? match.map(units) : {
                captures: Array.from(match, capture),
                index: match.index,
                input: units(match.input),
                indices: Array.from(match.indices, range => range ?? null),
                namedIndices: entries(match.indices.groups).map(([name, range]) => [name, range ?? null]),
            };
            console.log(JSON.stringify({...row, result, end: stream.pos, lastAfter: regex.lastIndex}));
        }
    }

    record('^([a&&A])$', ['a', 'A', 'b', '']);
    record('^([A--a])$', ['a', 'A', '']);
    record('^([a&&A])$', ['a', 'A'], {flags: 'dv'});
    record('^([A--a])$', ['a', 'A'], {flags: 'dv'});
    record('^[[A-Z]&&[a-z]]$', ['K', 'k', 'K', 'S', 'ſ', 'ı', 'İ']);
    record('^[[A-Z]--[a-k]--[l-y]]$', ['k', 'K', 'z', 'Z', 'ſ']);
    record('^[[[a&&A]B]&&[a-b]]$', ['A', 'b', 'C']);
    record(R`^[[\x41-\u0043]&&b&&[A-C]]$`, ['A', 'b', 'B', 'C']);
    record(R`^[\&--x]$`, ['&', 'x']);
    record('^[Σ&&ς]$', ['Σ', 'σ', 'ς', 'Τ']);
    record('^[[Σ-Τ]--ς]$', ['Σ', 'ς', 'Τ', 'τ']);
    record('^[ß&&ẞ]$', ['ß', 'ẞ', 'ss']);
    record('^[[İı]&&[Ii]]$', ['İ', 'ı', 'I', 'i']);
    record(R`^[\uD801\uDC00&&𐐨]$`, ['𐐀', '𐐨', '𐐁']);
    record(R`^[[\uD7FF-\uD801]--\uD800]$`, ['\uD7FF', '\uD800', '\uD801', '𐐀']);

    record('^(?i:[a&&A])(?-i:[a--A])$', ['Aa', 'AA', 'ba'], {flags: 'dv'});
    record('^(?-i:[a--A])(?i:[a&&A])$', ['aA', 'AA', 'ab']);
    record(R`^(?<head>[𐐀&&𐐨])(?<tail>[Σ&&ς])?\k<head>$`, ['!𐐨σ𐐀', '!𐐨𐐀'], {pos: 1, consume: false});
    record('^.(?<=(?<head>[𐐀&&𐐨]))(!)$', ['𐐀!', '𐐁!']);
    record('([a&&A]+)', ['xAa', 'AaA', 'bAa'], {flags: 'diyv', lastIndex: 1});
    record('[K&&k]+', ['xxKKaKKbK', 'xxQQ'], {flags: 'dgiv', pos: 2, lastIndex: 42});
    record('[a&&A]+', ['xAa'], {consume: false});

    for (const source of ['[a&&&]', '[a&&A--B]', '[A-C&&a]', '[a&&A-C]',
        '[A-C--a]', '[a--A-C]', '[[Z-A]--a]', '[a&&]', '[&&a]', '[a--]', '[a--A']) {
        record(source, ['a']);
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
