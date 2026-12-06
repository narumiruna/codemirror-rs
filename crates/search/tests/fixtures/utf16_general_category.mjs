// Unicode 17.0 (for example, Node 26). The shared loader verifies the SHA-512
// of Search, State, View, and their dependencies before extracting them.
// node crates/search/tests/fixtures/utf16_general_category.mjs <npm-archive-root>
// Add --table to generate the Rust range table instead of the test fixture.
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const categories = [
    'Cc Control cntrl', 'Cf Format', 'Cn Unassigned', 'Co Private_Use', 'Cs Surrogate',
    'Ll Lowercase_Letter', 'Lm Modifier_Letter', 'Lo Other_Letter', 'Lt Titlecase_Letter', 'Lu Uppercase_Letter',
    'Mc Spacing_Mark', 'Me Enclosing_Mark', 'Mn Nonspacing_Mark',
    'Nd Decimal_Number digit', 'Nl Letter_Number', 'No Other_Number',
    'Pc Connector_Punctuation', 'Pd Dash_Punctuation', 'Pe Close_Punctuation', 'Pf Final_Punctuation',
    'Pi Initial_Punctuation', 'Po Other_Punctuation', 'Ps Open_Punctuation',
    'Sc Currency_Symbol', 'Sk Modifier_Symbol', 'Sm Math_Symbol', 'So Other_Symbol',
    'Zl Line_Separator', 'Zp Paragraph_Separator', 'Zs Space_Separator',
].map(row => row.split(' '));
const groups = [
    'C Other', 'L Letter', 'LC Cased_Letter', 'M Mark Combining_Mark', 'N Number',
    'P Punctuation punct', 'S Symbol', 'Z Separator',
].map(row => row.split(' '));
const names = [...categories, ...groups];
const property = (name, inverse = false) => `\\${inverse ? 'P' : 'p'}{${name}}`;
const point = n => String.fromCodePoint(n);
const units = text => text === undefined ? '-' : Array.from({length: text.length},
    (_, i) => text.charCodeAt(i).toString(16)).join(',');
const lines = doc => doc.toJSON().map(units).join('/');
const R = String.raw;

assert.equal(process.versions.unicode, '17.0');
const archives = resolve(process.argv[2]);
const table = process.argv[3] === '--table';
assert.equal(process.argv.length, table ? 4 : 3);
const root = mkdtempSync(join(tmpdir(), 'search-category-'));
try {
    const {load, pins} = pinnedModules(archives, root, {offline: true});
    for (const [name, version] of [['search', '6.7.3'], ['state', '6.7.6'], ['view', '6.44.0']]) {
        assert.equal(pins.get(`@codemirror/${name}`).version, version);
    }
    const {Text, EditorState} = await load('@codemirror/state');
    const {RegExpCursor, SearchQuery, replaceAll, search, setSearchQuery} = await load('@codemirror/search');
    if (table) generateTable(Text, RegExpCursor);
    else capture({Text, EditorState, RegExpCursor, SearchQuery, replaceAll, search, setSearchQuery});
} finally {
    rmSync(root, {recursive: true, force: true});
}

function generateTable(Text, RegExpCursor) {
    const alphabet = (from, to) => Array.from({length: to - from}, (_, i) => point(from + i)).join('');
    // Contiguous surrogate units would form pairs. Treat them as the one Cs
    // interval between the two scalar sequences. The replay tests isolated
    // halves and real pairs through the same pinned cursor.
    const doc = Text.of([alphabet(0, 0xd800), alphabet(0xe000, 0x110000)]);
    const ranges = [[0xd800, 0xdfff, categories.findIndex(([short]) => short === 'Cs')]];
    for (const [i, [short]] of categories.entries()) {
        for (const {precise, match: [value]} of new RegExpCursor(doc, property(short) + '+')) {
            assert.ok(precise, short);
            const points = Array.from(value);
            const from = points[0].codePointAt(0), to = points.at(-1).codePointAt(0);
            assert.equal(to - from + 1, points.length, short);
            ranges.push([from, to, i]);
        }
    }
    ranges.sort((a, b) => a[0] - b[0]);
    let next = 0;
    for (const [from, to] of ranges) {
        assert.equal(from, next, 'every code point must have exactly one category');
        next = to + 1;
    }
    assert.equal(next, 0x110000);
    const rows = names.flatMap(([short, ...aliases]) => {
        const mask = categories.reduce((mask, [leaf], i) => {
            const included = short === 'LC' ? ['Ll', 'Lt', 'Lu'].includes(leaf) : leaf.startsWith(short);
            return included ? mask | (1 << i) : mask;
        }, 0);
        return [short, ...aliases].map(alias => [alias, mask]);
    }).sort(([a], [b]) => a < b ? -1 : Number(a > b));
    console.log('// Generated with tests/fixtures/utf16_general_category.mjs --table.');
    console.log('// Unicode 17.0; see docs/licenses/unicode-data.txt.');
    console.log('\npub(super) const ALIASES: &[(&str, u32)] = &[');
    for (const [alias, mask] of rows) console.log(`    ("${alias}", 0x${mask.toString(16)}),`);
    console.log('];');
    console.log('\n// Each entry is (first code point << 5) | category index. The next entry');
    console.log('// gives the exclusive end; the last run ends at 0x110000.');
    console.log('#[rustfmt::skip]\npub(super) const RUNS: &[u32] = &[');
    const packed = ranges.map(([from, , id]) => `0x${((from << 5) | id).toString(16)}`);
    for (let i = 0; i < packed.length; i += 9) console.log('    ' + packed.slice(i, i + 9).join(', ') + ',');
    console.log('];');
}

function capture({Text, EditorState, RegExpCursor, SearchQuery, replaceAll, search, setSearchQuery}) {
    const print = (...fields) => console.log(fields.join('\t'));
    const hits = (doc, pattern, flags, from, to) =>
        Array.from(new RegExpCursor(doc, pattern, {ignoreCase: flags === 'i'}, from, to), hit => {
            assert.ok(hit.precise, pattern);
            return hit;
        });
    function record(name, doc, pattern, flags = 'u', from = 0, to = doc.length) {
        const wire = hits(doc, pattern, flags, from, to).map(hit =>
            [hit.from, hit.to, ...Array.from(hit.match, units)].join(':')).join(';');
        print('cursor', name, lines(doc), pattern, flags, from, to, wire);
    }
    // Cover all category families, recent assignments, folds, and raw UTF-16
    // in the same probe. The table generator checks the whole Unicode domain.
    const probe = Text.of([
        '\0\r\n\x7f\xad\u0378\ue000\uffff\ud800x\udfff 🔬éꙀſKßǅ𐐀𐐨字あ\x02ᴬ\u0301\u20dd\u0903½\u2163٣_–(“?!’)]€^÷♠\u2028\u2029\u2003' +
            Array.from({length: 0x16eb9 - 0x16ea0}, (_, i) => point(0x16ea0 + i)).join(''),
        Array.from({length: Math.floor(0x110000 / 503)}, (_, i) => point(i * 503)).join('!'),
    ]);
    print('# Search 6.7.3 / State 6.7.6 / View 6.44.0; SHA-512 checked by pinned_modules.mjs');
    print('probe', lines(probe));
    function audit(pattern, flags) {
        const matches = hits(probe, pattern, flags, 0, probe.length);
        let hash = 0x811c9dc5;
        for (const {from, to} of matches) {
            for (const pos of [from, to]) hash = Math.imul(hash ^ pos, 0x1000193);
        }
        print('audit', pattern, flags, matches.length, (hash >>> 0).toString(16));
    }
    for (const group of names) {
        for (const alias of group) {
            for (const prefix of ['', 'gc=', 'General_Category=']) audit(property(prefix + alias) + '+', 'u');
        }
        for (const flags of ['u', 'i']) audit(property(group[0], true) + '+', flags);
        audit(property(group[0]) + '+', 'i');
    }
    for (const invalid of ['letter', 'LowercaseLetter', 'gc=L-L', 'GeneralCategory=Lu', 'gc=Alphabetic',
        'gc=Greek', 'gc=ASCII', 'gc=White_Space', 'gc=Emoji', 'Letter=Lu', 'gc=Lu=Ll', 'gc=']) {
        const pattern = property(invalid) + '+';
        assert.throws(() => hits(probe, pattern, 'u', 0, probe.length), SyntaxError, pattern);
        print('invalid', pattern);
    }
    record('greedy choice preserves the last capture', Text.of(['BKAbſz']), R`(\p{Lu}|(\p{Ll}))+`);
    record('lazy choice leaves a letter for the suffix', Text.of(['éABCǅ!aeF']), R`(\p{Letter}+?)(\p{Uppercase_Letter})`);
    record('minimum iterations and union with a binary property', Text.of(['e©\u0301\u0301\u20dd🚲🏖🚲𐐀']), R`([\p{gc=Mark}\p{Emoji}]){2,}`);
    record('u complements before folding', Text.of(['ſKAZab ǅéß𐐀𐐨']), R`(\P{Lu})+`, 'i');
    record('negated bracket complements after folding', Text.of(['ſKAZab ǅéß𐐀𐐨']), R`([^\p{Lu}])+`, 'i');
    record('adjacent scopes keep their own case flags', Text.of(['AaKǅ AaKaǅ']), R`(?i:(\p{Lu})+)(?-i:(\p{Ll}))`);
    record('a right cut exposes a high surrogate as category Cs', Text.of(['Z🚲']), R`(\p{gc=Cs})+`, 'u', 0, 2);
    record('a later line can start on a lone low surrogate', Text.of(['AZ', '\udc00\ud800🚲']), R`(\p{Cs})+`);
    record('point above the BMP retains both capture units', Text.of(['A𐐀𐐨']), R`(\p{Lu})+`, 'i', 1);
    record('Unicode 17 Beria Erfe letters fold but unassigned points do not',
        Text.of(['A' + point(0x16ea0) + point(0x16ebb) + point(0x16eba)]), R`(\p{Lu})+|(\p{Cn})+`, 'i');
    record('u2028, u2029 and stored LF in a multiline scan', Text.of(['A\u2028\u2029', '\u2029B']), R`(\p{Separator}|\n)+`);

    for (const [name, doc, pattern, flags, replacement] of [
        ['named and unset category captures', Text.of(['🜁 ❤ é. Ⅷ\u0301', 'e4\u20dd!Ⅲ!']), R`(?<n>\p{Number}+)(\p{Mark}+)?`, 'u', '$2[$1]'],
        ['case modes and original astral units', Text.of(['a𐐨K 中 a', '𐐀ſß']), R`(\p{Lu})+`, 'i', '<$1:$&>'],
        ['raw lone surrogate and logical break', Text.of(['Z\ud800\u2028', 'A\udc00']), R`([\p{Surrogate}\p{Z}]|\n)+`, 'u', '<$1>'],
    ]) {
        const query = new SearchQuery({search: pattern, regexp: true, caseSensitive: flags === 'u', replace: replacement});
        assert.ok(query.valid, name);
        let state = EditorState.create({doc, extensions: [search()]});
        state = state.update({effects: setSearchQuery.of(query)}).state;
        let tx;
        assert.ok(replaceAll({state, dispatch(spec) { tx = state.update(spec); }}), name);
        const changes = [];
        tx.changes.iterChanges((from, to, _fromB, _toB, inserted) => changes.push(`${from}:${to}:${lines(inserted)}`));
        print('replace', name, lines(doc), pattern, flags, replacement, changes.join(';'), lines(tx.newDoc));
    }
}
