// Run with Node: ranking_utf16.mjs <archive directory> [pin manifest]
// Redirect stdout to ranking_utf16.tsv. The default collation reference is en-US.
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
const locale = new Intl.Collator().resolvedOptions().locale;
assert.equal(locale, 'en-US');
const autocomplete = esm('@codemirror/autocomplete', '6.20.4');
const state = esm('@codemirror/state', '6.7.6');
const helpers = runInNewContext(`
    ${extract(state, 'function surrogateLow(', 'const DefaultSplit')}
    ({ codePointAt, codePointSize, fromCodePoint });
`);
const compare = autocomplete.match(/^ +compareCompletions: (.+),$/m)[1];
const { sortOptions, compareCompletions } = runInNewContext(`
    ${extract(autocomplete, 'class Option {', 'function cur(')}
    ${extract(autocomplete, 'class FuzzyMatcher {', 'const completionConfig')}
    ${extract(autocomplete, 'function score(option)', 'class CompletionDialog')}
    const compareCompletions = ${compare};
    ({ sortOptions, compareCompletions });
`, { ...helpers, completionConfig: Symbol('completionConfig') });
console.log(`# Node ${process.version}, ICU ${process.versions.icu}, Unicode ${process.versions.unicode}, locale ${locale}`);
console.log('# String fields contain comma-separated hex UTF-16 units; - is absent, ~ is empty.');
console.log('# Compare rows give the pinned default collation classes for the keys in that case.');

function units(text) {
    if (text === undefined) return '-';
    return Array.from({ length: text.length }, (_, i) => text.charCodeAt(i).toString(16)).join(',') || '~';
}
function emit(...fields) {
    console.log(fields.join('\t'));
}
function rank(name, doc, sources, { strict = false, order = 'equal' } = {}) {
    const active = sources.map((source, id) => ({
        source: id,
        hasResult: () => true,
        from: source.from ?? 0,
        to: source.to ?? doc.length,
        result: { filter: source.filter, options: source.options.map((option, index) => ({ ...option, index })) },
    }));
    const compare = {
        equal: () => 0,
        locale: compareCompletions,
        'reverse-detail': (a, b) => {
            const x = b.detail ?? '', y = a.detail ?? '';
            return x < y ? -1 : x > y ? 1 : 0;
        },
    }[order];
    const rows = sortOptions(active, {
        facet: () => ({ filterStrict: strict, compareCompletions: compare }),
        sliceDoc: (from, to) => doc.slice(from, to),
    });
    console.log();
    emit('case', name, strict ? 'strict' : 'fuzzy', order, units(doc));
    if (order === 'locale') {
        const keys = [...new Set(sources.flatMap(s => s.options.map(o => o.sortText || o.label)))];
        const cmp = (a, b) => compareCompletions({ label: a }, { label: b });
        keys.sort(cmp);
        let group = 0;
        keys.forEach((key, i) => {
            if (i && cmp(keys[i - 1], key)) group++;
            emit('compare', units(key), group);
        });
    }
    for (const { from, to, result } of active) {
        emit('source', from, to, result.filter === false ? 'false' : 'true');
        for (const o of result.options) {
            const section = typeof o.section === 'string' ? { name: o.section } : o.section;
            emit('option', ...[o.label, o.displayLabel, o.sortText, o.detail, o.type, o.info, o.apply].map(units),
                o.boost ?? '-', units(section?.name), section?.rank ?? '-');
        }
    }
    for (const { completion, source, score, match } of rows) {
        const ranges = [];
        for (let i = 0; i < match.length; i += 2) ranges.push(`${match[i]}:${match[i + 1]}`);
        emit('row', source, completion.index, score, ranges.join(',') || '-');
    }
}
const hi = '\ud83d', lo = '\ude00', pair = hi + lo;
const labels = (...label) => ({ options: label.map(label => ({ label })) });

rank('source-local fuzzy state and unfiltered prefix scores', 'fb/fb', [
    { to: 2, ...labels('frob', 'parse_foo_bar', 'fbExact', 'skip') },
    { from: 3, ...labels('read_foo_bar', 'foo-bar') },
    { filter: false, options: [{ label: 'other', boost: -99 }, { label: 'unmatched' }] },
    { from: 3, ...labels('rb', 'another_foo_bar') },
    { filter: false, ...labels('tail') },
]);
rank('fuzzy literal prefix can end at a high surrogate', 'a' + pair, [
    { to: 2, ...labels('a' + pair, 'za' + pair, 'a' + hi, 'a' + lo, 'a\ufffd') },
]);
rank('fuzzy literal can start at a low surrogate', pair + 'b', [
    { from: 1, ...labels(pair + 'b', lo + 'b!', hi + 'b') },
]);
rank('fuzzy adjacent matches can end inside a pair', 'A' + pair, [
    { options: [{ label: 'a' + pair, boost: 19 }, { label: 'A' + pair }, { label: 'za' + pair },
        { label: 'a' + pair + '!', displayLabel: 'alias' }, { label: 'a' + pair + '?', displayLabel: '' }] },
]);
rank('strict clips and folds without replacing surrogates', 'A' + pair + lo, [
    { to: 2, ...labels('a' + pair, 'A' + hi, 'a' + hi, 'a' + lo, 'a\ufffd', 'zA' + hi) },
    { from: 2, to: 3, ...labels(lo + '!', hi, '\ufffd', '') },
], { strict: true });
rank('fuzzy single lone unit does not match a paired scalar', hi, [
    labels(pair, hi, lo, '\ufffd', hi + 'x'),
]);
rank('empty strict result has a zero-length highlight', pair, [
    { from: 1, to: 1, ...labels('', hi, pair) },
    { filter: false, options: [{ label: lo, displayLabel: 'low', boost: 99 }] },
], { strict: true });
rank('default comparator uses sortText then label and stable collation ties', '', [
    { options: [{ label: lo }, { label: hi }, { label: '\ufffd' }, { label: 'Éclair' }, { label: 'éclair' },
        { label: 'e\u0301clair' }, { label: 'eclair' }, { label: 'file2' }, { label: 'file10' },
        { label: 'after', sortText: 'Z' }, { label: 'earlier', sortText: 'A' }, { label: '', sortText: '' },
        { label: 'first', sortText: hi }, { label: 'L', sortText: '' }] },
    labels('ÉCLAIR', 'eCLAIR'),
], { order: 'locale' });
rank('default collation preserves implicit weights and secondary ties', '', [
    labels(...['\ud7ff', '\ud800', '\ud801', '\udbff', '\udc00', '\udfff', '\ue000', '\ue001', '\ufffd',
        '\uffff', '\u0378', '\u{f0000}', '猫', 'ﬃ', 'ffi', 'ß', 'ss', 'ﬁ', 'fi', 'ﬁ\u0301', 'ñ', 'n\u0303',
        '\u{10000}', '\ud83d\ude00', '\ud800\u0301', '\ud800A', '\ud800a', '\ud800\u0000', '\ud800\ud800',
        '\ue000\ue000', '\ud800\ue000', '\ue000\ud800', '\udfff\ud800', '\udfff\ue000',
        'a\ud800', 'á\ud800', 'A\ud800', 'a\ud801', 'a\u0301\ud800', 'a\ud800\u0301']),
], {order: 'locale'});
rank('custom comparator sees metadata only for tied scores', 'v', [
    { options: [{ label: 'v0', detail: 'a', boost: 1 }, { label: 'v1', detail: lo }, { label: 'v2', detail: hi },
        { label: 'v3', detail: lo }, { label: 'v4' }] },
    { filter: false, ...labels('v5', 'v6') },
], { order: 'reverse-detail' });
rank('duplicate preference uses the immediately previous option', 'v', [
    { options: [{ label: 'value', type: 'function', info: 'first' }, { label: 'value' },
        { label: 'value', type: 'keyword', info: 'third' }, { label: 'value', type: 'class' },
        { label: 'value', boost: 0 }, { label: 'value', detail: '' },
        { label: 'value', apply: '' }, { label: 'value', apply: 'v()', info: '' },
        { label: 'value', apply: 'v()', info: hi }, { label: 'valueElse' }, { label: 'value', info: 'not adjacent' },
        { label: 'value', detail: hi }, { label: 'value', detail: '\ufffd' }] },
]);
rank('duplicates can retain a different source range and section score', hi + '/' + hi, [
    { to: 1, ...labels(hi) },
    { from: 2, options: [{ label: hi, info: 'definition', section: 'Definitions' }] },
]);
rank('mixed sections and first surviving declaration', 'fo', [
    { options: [{ label: 'miss', section: { name: 'Tools', rank: -1 } },
        { label: 'fo', section: { name: 'Zulu', rank: 'dynamic' } },
        { label: 'fold', section: 'Tools' }, { label: 'font', section: { name: 'Other', rank: 'dynamic' } },
        { label: 'format', section: { name: 'Tools', rank: 1 } },
        { label: 'for', section: { name: 'First', rank: 5 } }, { label: 'foo', section: { name: 'Last', rank: 1000000001 } },
        { label: 'forward', section: pair }, { label: 'fox', section: hi }, { label: 'foxy', section: lo },
        { label: 'foobar', section: '\ue000' }, { label: 'fooBar' }] },
    { filter: false, options: [{ label: 'recent', section: { name: 'Cached', rank: 'dynamic' } },
        { label: 'recent2', section: { name: 'Other', rank: 'dynamic' }, boost: 99 }] },
]);
rank('zero best score is replaced by next dynamic score', 'fo', [
    { options: [{ label: 'fo', section: { name: '__proto__', rank: 'dynamic' } },
        { label: 'format', section: { name: '__proto__', rank: 'dynamic' } },
        { label: 'fold', boost: 1, section: { name: 'constructor', rank: 'dynamic' } },
        { label: 'fork', section: 'before' }, { label: 'fox', section: { name: '' } }] },
]);
