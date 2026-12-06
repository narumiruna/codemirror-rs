// Use PropertyAliases.txt from https://www.unicode.org/Public/17.0.0/ucd/.
// node crates/search/tests/fixtures/utf16_binary_properties.mjs <ucd-root> <npm-archive-root> --check
// Use --table or --fixture instead to print the corresponding generated file.
import assert from 'node:assert/strict';
import {createHash} from 'node:crypto';
import {mkdtempSync, readFileSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const END = 0x110000;
const MASK_BITS = 8;
const point = String.fromCodePoint;
const hex = n => n.toString(16);
const units = text => text === undefined ? '-' : Array.from({length: text.length},
    (_, i) => hex(text.charCodeAt(i))).join(',');
const atom = (name, inverse = false) => `\\${inverse ? 'P' : 'p'}{${name}}`;
const variants = [[false, false], [true, false], [false, true], [true, true]]; // inverse, ignoreCase
const R = String.raw;

assert.equal(process.versions.node, '26.10.0');
assert.equal(process.versions.unicode, '17.0');
const [, , ucd, archives, mode] = process.argv;
assert.equal(process.argv.length, 5);
assert.ok(['--table', '--fixture', '--check'].includes(mode));

const aliasBytes = readFileSync(join(ucd, 'PropertyAliases.txt'));
assert.equal(createHash('sha256').update(aliasBytes).digest('hex'),
    '4441f573caf952ffece1d7c892e7715bd7136dfc26f96eb6f268bf1e474715fb');
const [, binarySection] = aliasBytes.toString('utf8').split('# Binary Properties\n');
const groups = binarySection.split('\n').map(line => line.split('#', 1)[0].trim()).filter(Boolean)
    .map(row => [...new Set(row.split(/\s*;\s*/u))]);
groups.push(['ASCII'], ['Any'], ['Assigned']); // ECMAScript names not in PropertyAliases.txt.

// Scan fixed-width strings over the entire code-point domain. Separate high
// and low surrogates so the oracle sees each of them as an unpaired unit.
const starts = [0, 0xd800, 0xdc00, 0xe000, 0x10000, END];
const alphabet = starts.slice(0, -1).map((lo, i) => [lo, lo < 0x10000 ? 1 : 2,
    Array.from({length: starts[i + 1] - lo}, (_, n) => point(lo + n)).join('')]);
function scan(source) {
    const ranges = [];
    const regex = new RegExp(source + '+', 'gu');
    for (const [base, width, text] of alphabet) {
        for (const {index, 0: value} of text.matchAll(regex)) {
            const lo = base + index / width, end = lo + value.length / width;
            if (ranges.at(-1)?.[1] === lo) ranges.at(-1)[1] = end;
            else ranges.push([lo, end]);
        }
    }
    return ranges;
}
function complement(ranges) {
    const result = [];
    let start = 0;
    for (const [lo, end] of ranges) {
        if (start < lo) result.push([start, lo]);
        start = end;
    }
    if (start < END) result.push([start, END]);
    return result;
}
function accepts(source) {
    try {
        new RegExp(source, 'u');
        return true;
    } catch (error) {
        assert.ok(error instanceof SyntaxError, source);
        return false;
    }
}

const properties = [];
const rejected = [];
for (const aliases of groups) {
    const supported = accepts(atom(aliases[0]));
    for (const alias of aliases) {
        for (const inverse of [false, true]) assert.equal(accepts(atom(alias, inverse)), supported, alias);
    }
    if (supported) {
        const ranges = scan(atom(aliases[0]));
        const inverse = complement(ranges);
        for (const alias of aliases) {
            assert.deepEqual(scan(atom(alias)), ranges, alias);
            assert.deepEqual(scan(atom(alias, true)), inverse, alias);
        }
        properties.push({aliases, ranges});
    } else rejected.push(...aliases);
}
assert.equal(properties.length, 53);
assert.equal(new Set(properties.flatMap(({aliases}) => aliases)).size, 99);

// At each boundary, toggle the bit for each property that starts or ends.
const events = new Map();
for (const [id, {ranges}] of properties.entries()) {
    const bit = 1n << BigInt(id);
    for (const range of ranges) {
        for (const boundary of range) events.set(boundary, (events.get(boundary) ?? 0n) ^ bit);
    }
}
const boundaries = [...events.keys()].sort((a, b) => a - b);
assert.equal(boundaries[0], 0);
assert.equal(boundaries.at(-1), END);

function generateTable() {
    const output = [
        '// Generated with tests/fixtures/utf16_binary_properties.mjs --table.',
        '// Node 26.10.0 / Unicode 17.0; see docs/licenses/unicode-data.txt.',
        '',
        'pub(super) const ALIASES: &[(&str, u8)] = &[',
    ];
    const aliases = properties.flatMap(({aliases}, id) => aliases.map(alias => [alias, id]));
    aliases.sort(([a], [b]) => a < b ? -1 : Number(a > b));
    for (const [alias, id] of aliases) output.push(`    ("${alias}", ${id}),`);
    output.push('];', '', '// Each entry starts a run: (first code point << MASK_BITS) | mask index.',
        '// The next entry gives the exclusive end; the last run ends at 0x110000.',
        `pub(super) const MASK_BITS: u32 = ${MASK_BITS};`);
    const masks = new Map();
    const runs = [];
    let mask = 0n;
    for (const boundary of boundaries.slice(0, -1)) {
        mask ^= events.get(boundary);
        if (!masks.has(mask)) masks.set(mask, masks.size);
        assert.ok(masks.size <= 2 ** MASK_BITS);
        runs.push((boundary << MASK_BITS) | masks.get(mask));
    }
    assert.equal(mask ^ events.get(END), 0n);
    function array(name, type, values, columns) {
        output.push('', '#[rustfmt::skip]', `pub(super) const ${name}: &[${type}] = &[`);
        for (let i = 0; i < values.length; i += columns) {
            output.push(`    ${values.slice(i, i + columns).map(n => '0x' + hex(n)).join(', ')},`);
        }
        output.push('];');
    }
    array('RUNS', 'u32', runs, 9);
    array('MASKS', 'u64', [...masks.keys()], 5);
    return output.concat('').join('\n');
}

async function generateFixture() {
    const root = mkdtempSync(join(tmpdir(), 'search-binary-properties-'));
    try {
        const {load, pins} = pinnedModules(resolve(archives), root, {offline: true});
        for (const [name, version] of [['search', '6.7.3'], ['state', '6.7.6'], ['view', '6.44.0']]) {
            assert.equal(pins.get(`@codemirror/${name}`).version, version);
        }
        const {Text} = await load('@codemirror/state');
        const {RegExpCursor, SearchQuery} = await load('@codemirror/search');
        return capture(Text, RegExpCursor, SearchQuery);
    } finally {
        rmSync(root, {recursive: true, force: true});
    }
}

function capture(Text, RegExpCursor, SearchQuery) {
    const rows = ['# Node 26.10.0 / Unicode 17.0; SHA-512 checked Search 6.7.3 / State 6.7.6 / View 6.44.0'];
    const print = (...fields) => rows.push(fields.join('\t'));
    const hits = (doc, source, ignoreCase, from = 0, to = doc.length) =>
        Array.from(new RegExpCursor(doc, source, {ignoreCase}, from, to), hit => {
            assert.ok(hit.precise, source);
            return hit;
        });
    function audit(doc, source, ignoreCase) {
        const matches = hits(doc, source, ignoreCase);
        let hash = 0x811c9dc5;
        for (const {from, to} of matches) {
            for (const pos of [from, to]) hash = Math.imul(hash ^ pos, 0x1000193);
        }
        return `${matches.length}:${hex(hash >>> 0)}`;
    }
    // Both sides of every membership transition, plus unpaired UTF-16 units
    // and fold groups that cross the ASCII boundary.
    const points = new Set([0x41, 0x4b, 0x53, 0x6b, 0x73, 0x17f, 0x212a]);
    for (const boundary of boundaries) {
        for (const cp of [boundary - 1, boundary]) {
            if (cp >= 0 && cp < END && (cp < 0xd800 || cp >= 0xe000)) points.add(cp);
        }
    }
    const probe = Text.of([[...points].sort((a, b) => a - b).map(cp => point(cp)).join(''), '\ud800A\udc00!\udbff']);
    print('probe', probe.toJSON().map(units).join('/'));
    for (const {aliases} of properties) {
        const checks = variants.map(([inverse, ignoreCase]) => audit(probe, atom(aliases[0], inverse) + '+', ignoreCase));
        for (const alias of aliases) assert.equal(audit(probe, atom(alias) + '+', false), checks[0], alias);
        print('audit', aliases.join(','), checks.join(','));
    }

    const strings = ['Basic_Emoji', 'Emoji_Keycap_Sequence', 'RGI_Emoji', 'RGI_Emoji_Flag_Sequence',
        'RGI_Emoji_Modifier_Sequence', 'RGI_Emoji_Tag_Sequence', 'RGI_Emoji_ZWJ_Sequence'];
    // These are valid properties of strings with `v`. Stock Search uses `u`.
    for (const name of strings) assert.doesNotThrow(() => new RegExp(atom(name), 'v'), name);
    const invalidAtoms = [...new Set(rejected)].concat(strings, ['alphabetic', 'alpha', 'ASCIIHexDigit',
        'ASCII-Hex-Digit', 'ALPHABETIC', 'IDStart', 'IDC ', ' ID_Continue', 'EXTPICT', 'Whitespace',
        'White_space', 'wspace', 'white_space', 'Alphabetic=Yes', 'Alpha=Y', 'ASCII=No',
        'gc=Alphabetic', 'sc=Emoji', 'Binary_Property=Alphabetic', 'ASCII=ASCII', '', 'Age=17.0', 'Block=Basic_Latin'])
        .flatMap(name => [atom(name), atom(name, true)]);
    invalidAtoms.push(R`[\p{Alpha}-z]`, R`[a-\P{ID_Start}]`, R`[\q{a|b}]`);
    const invalidDoc = Text.of(['a']);
    for (const invalid of invalidAtoms) {
        for (const suffix of ['', '+']) {
            const source = invalid + suffix;
            for (const ignoreCase of [false, true]) {
                assert.throws(() => hits(invalidDoc, source, ignoreCase), SyntaxError, source);
                assert.equal(new SearchQuery({search: source, regexp: true, caseSensitive: !ignoreCase}).valid, false, source);
            }
            print('invalid', source);
        }
    }

    function record(name, lines, source, ignoreCase = false, from = 0, to) {
        const doc = Text.of(lines);
        to ??= doc.length;
        const wire = hits(doc, source, ignoreCase, from, to).map(hit =>
            [hit.from, hit.to, ...Array.from(hit.match, units)].join(':')).join(';');
        print('cursor', name, lines.map(units).join('/'), source, Number(ignoreCase), from, to, wire);
    }
    record('lazy identifier leaves one continue point for the suffix', ['!aé\u03019𐐀2'],
        R`(?<head>\p{IDS}\p{IDC}+?)(\p{IDC})`);
    record('priority clears an emoji capture when the next branch wins', ['👍🏽#©💡!', '2️⃣?'],
        R`(\p{EComp}|(\p{Emoji}))+`);
    record('Unicode 17 binary, script, and category sets share a class',
        ['A' + point(0x16ea0) + point(0x16ebb) + point(0x323b0) + point(0x1faef) + '!3'],
        R`([\p{sc=Berf}\p{UIdeo}\p{EPres}\p{gc=Nd}]){2,}`);
    record('u complements fold after inversion', ['KKkſSs1𐐀'], R`(\P{ASCII})+`, true);
    record('negated brackets invert after folding', ['KKkſSs1𐐀'], R`([^\p{ASCII}])+`, true);
    record('two case scopes use different uppercase sets', ['KkA aAA𐐨𐐀'], R`(?i:(\p{Upper})+)(?-i:(\p{Upper}))`);
    record('assigned includes a high surrogate exposed by a right cut', ['A𐐀'], R`(\p{Assigned})+`, false, 1, 2);
    record('noncharacter matches astral points, not lone surrogate units', ['\ud800A\udc00\uffff' + point(0x10ffff)],
        R`(\p{NChar})+|(\P{Assigned})+`);
    record('range start skips a pair tail and a lone low surrogate', ['🚲\udc00🦀'], R`(\p{EPres})+`, false, 1);
    record('white space includes NEL, excludes BOM, and can include stored LF', ['\ufeff \u0085', '\u2028\tX'],
        R`([\p{WSpace}\n])+`);
    record('white space alone does not switch window types', ['\ufeff \u0085', '\u2028\tX'], R`(\p{space})+`);
    return rows.concat('').join('\n');
}

if (mode === '--table') process.stdout.write(generateTable());
if (mode === '--fixture') process.stdout.write(await generateFixture());
if (mode === '--check') {
    const table = '../../src/search/utf16/regexp/thompson/property_tables/binary.rs';
    const fixture = 'utf16_binary_properties.tsv';
    assert.ok(readFileSync(new URL(table, import.meta.url), 'utf8') === generateTable(), 'regenerate binary.rs with --table');
    assert.ok(readFileSync(new URL(fixture, import.meta.url), 'utf8') === await generateFixture(), 'regenerate utf16_binary_properties.tsv with --fixture');
}
