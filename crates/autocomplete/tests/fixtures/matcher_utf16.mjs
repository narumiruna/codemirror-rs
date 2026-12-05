// Run with Node: matcher_utf16.mjs <archive directory> [pin manifest]
// Redirect stdout to matcher_utf16.txt. Each group uses one matcher instance.
import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import { runInNewContext } from 'node:vm';

const [archives, manifest = new URL('../../../../docs/codemirror-upstream.json', import.meta.url)] = process.argv.slice(2);
const pins = JSON.parse(readFileSync(manifest)).packages;
function esm(name, version) {
    const pin = pins.find(pin => pin.name === name);
    assert.equal(pin.version, version);
    const archive = join(archives, name.replace('/', '__'), `${name.split('/')[1]}-${version}.tgz`);
    assert.equal(`sha512-${createHash('sha512').update(readFileSync(archive)).digest('base64')}`, pin.integrity);
    console.log(`# ${name} ${version} ${pin.integrity}`);
    return execFileSync('tar', ['-xOzf', archive, 'package/dist/index.js'], { encoding: 'utf8' });
}
function extract(source, from, to) {
    const start = source.indexOf(from), end = source.indexOf(to, start);
    assert(start >= 0 && end > start, `Missing ${from} or ${to}`);
    return source.slice(start, end);
}
const autocomplete = esm('@codemirror/autocomplete', '6.20.4');
const state = esm('@codemirror/state', '6.7.6');
const helpers = runInNewContext(`
    ${extract(state, 'function surrogateLow(', 'const DefaultSplit')}
    ({ codePointAt, codePointSize, fromCodePoint });
`);
const { FuzzyMatcher, StrictMatcher } = runInNewContext(`
    ${extract(autocomplete, 'class FuzzyMatcher {', 'const completionConfig')}
    ({ FuzzyMatcher, StrictMatcher });
`, helpers);
console.log(`# Node ${process.version}, Unicode ${process.versions.unicode}`);
console.log('# mode group pattern; each result row: score ranges label (hex UTF-16 units, *repeat)');

function units(str) {
    const runs = [];
    for (let i = 0, j; i < str.length; i = j) {
        for (j = i + 1; j < str.length && str[j] === str[i]; j++) {}
        const hex = str.charCodeAt(i).toString(16);
        runs.push(j === i + 1 ? hex : `${hex}*${j - i}`);
    }
    return runs.join(',') || '-';
}
function group(mode, name, pattern, ...words) {
    console.log(`\n${mode} ${name} ${units(pattern)}`);
    const matcher = new (mode === 'fuzzy' ? FuzzyMatcher : StrictMatcher)(pattern);
    for (const word of words) {
        const result = matcher.match(word);
        const ranges = [];
        if (result) {
            for (let i = 0; i < result.matched.length; i += 2)
                ranges.push(`${result.matched[i]}:${result.matched[i + 1]}`);
        }
        console.log(`${result?.score ?? 'none'} ${ranges.join(',') || '-'} ${units(word)}`);
    }
}
const f = (...args) => group('fuzzy', ...args);
const s = (...args) => group('strict', ...args);
const x = n => 'x'.repeat(n);
const hi = '\ud83d', lo = '\ude00', pair = hi + lo;

f('empty', '', '', 'a' + hi);
s('empty', '', '', 'a' + hi);
f('lone-high', hi, pair, hi, hi + 'x', hi + hi, lo, '\ufffd', 'x' + hi);
f('lone-low', lo, pair, lo, lo + 'x', '\ufffd');
f('replacement', '\ufffd', hi, lo, '\ufffd');
f('paired', pair, hi, hi + 'x', pair, pair + 'x', 'x' + pair);
s('lone-high', hi, pair, hi, hi + 'x', lo, '\ufffd');
s('lone-low', lo, pair, lo, lo + 'x', '\ufffd');
s('paired', pair, hi, pair, pair + 'x');
f('literal-clips-high', 'a' + hi, 'a' + pair, 'za' + pair, x(200) + 'a' + pair);
f('literal-starts-at-low', lo + 'b', pair + 'b', lo + 'b!');
f('folded-scan-distinguishes-high', 'A' + hi, 'a' + pair, 'a' + hi, hi + 'a');
s('clipped-prefix-fold', 'A' + hi, 'A' + pair, 'a' + pair, 'a' + hi, 'a');
f('astral-adjacent-end', 'A' + pair, 'a' + pair, 'za' + pair, 'A' + pair);
f('astral-word-ranges', '𐐨b', '𐐀-Bar', '𐐀-bar', '𐐨b');
f('split-astral-and-lone', pair + hi + 'B', pair + 'x' + hi + '-b');

f('upper-expansion-first-point', 'ß', 'SS', 'ẞ', 'ß');
f('lower-expansion-first-point', 'İ', 'item', 'İ');
f('latin-folds', 'café', 'CAFÉTitle', 'cafe\u0301Title');
f('below-word-type-boundary', 'éβ', 'x-é-Β', 'é-Β');
f('at-word-type-boundary', 'ÿβ', 'x-ÿ-Β', 'ÿ-Β');
s('lower-expansion-not-truncated', 'İ', 'i', 'i\u0307', 'İtail');
s('lower-expansion-in-prefix', 'İA' + hi, 'İa' + pair, 'ia' + pair, 'İa' + lo);
s('lowercase-final-sigma', 'ΟΣ', 'οςΑ', 'οσΑ');
s('lowercase-across-ignorable', 'ΟΣ\u0301Α', 'οσ\u0301α', 'ος\u0301α');
s('lowercase-lone-surrogate-boundary', 'ΟΣ' + hi + 'Α', 'ος' + hi + 'α!', 'οσ' + hi + 'α!');
s('astral-lowercase', '𐐨', '𐐀!', '𐐨!', hi);

f('scan-limit', 'AB', x(198) + 'ab', x(199) + 'ab', x(200) + 'ab', x(200) + 'AB');
f('pair-crosses-limit', 'A' + pair, x(198) + 'a' + pair, x(199) + 'a' + pair);
f('pair-takes-two-units', pair + 'B', x(197) + pair + 'b', x(198) + pair + 'b');
f('lone-takes-one-unit', 'A' + hi, x(198) + 'a' + hi, x(199) + 'a' + hi);
f('word-limit', 'fb', 'f' + x(197) + '-b', 'f' + x(198) + '-b');
f('lowercase-test-past-limit', 'fb', 'FOOBAR', 'FOOBAR' + '!'.repeat(195) + 'x');
s('strict-past-limit', x(200) + 'A', x(200) + 'a!', x(200) + 'A');

f('word-buffer-fresh-after-precheck', 'fb', 'foo', 'fbExact', 'parse_foo_bar');
f('word-buffer-retained-after-no-result', 'fb', 'frob', 'parse_foo_bar');
f('word-buffer-retained-after-direct', 'fb', 'foo-fb', 'parse_foo_bar');
f('word-buffer-reset-for-new-source', 'fb', 'parse_foo_bar');
