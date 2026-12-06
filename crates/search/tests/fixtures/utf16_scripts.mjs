// Get the four .txt inputs from https://www.unicode.org/Public/17.0.0/ucd/.
// node crates/search/tests/fixtures/utf16_scripts.mjs <ucd-root> <npm-archive-root> --check
// Use --table or --fixture instead to print the corresponding generated file.
import assert from 'node:assert/strict';
import {createHash} from 'node:crypto';
import {mkdtempSync, readFileSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const END = 0x110000;
const SHA256 = {
    PropertyAliases: '4441f573caf952ffece1d7c892e7715bd7136dfc26f96eb6f268bf1e474715fb',
    PropertyValueAliases: '64e9a5f76f7a1e8b5a47d6a1f9a26522a251208f5276bdfa1559dac7cf2e827a',
    Scripts: '9f5e50d3abaee7d6ce09480f325c706f485ae3240912527e651954d2d6b035bf',
    ScriptExtensions: 'ec2107e58825a1586acee8e0911ce18260394ac8b87e535ca325f1ccbeb06bc6',
};
const point = n => String.fromCodePoint(n);
const hex = n => n.toString(16);
const units = text => text === undefined ? '-' : Array.from({length: text.length},
    (_, i) => hex(text.charCodeAt(i))).join(',');
const pattern = (name, inverse = false) => `\\${inverse ? 'P' : 'p'}{${name}}+`;
const variants = [[false, false], [true, false], [false, true], [true, true]]; // inverse, ignoreCase
const R = String.raw;

assert.equal(process.versions.node, '26.10.0');
assert.equal(process.versions.unicode, '17.0');
const [, , ucd, archives, mode] = process.argv;
assert.equal(process.argv.length, 5);
assert.ok(['--table', '--fixture', '--check'].includes(mode));

function ucdRows(name) {
    const bytes = readFileSync(join(ucd, name + '.txt'));
    assert.equal(createHash('sha256').update(bytes).digest('hex'), SHA256[name], name);
    return bytes.toString('utf8').split('\n').map(line => line.split('#', 1)[0].trim())
        .filter(Boolean).map(line => line.split(';').map(field => field.trim()));
}

const propertyAliases = ucdRows('PropertyAliases');
const properties = ['sc', 'scx'].map(short => propertyAliases.find(([alias]) => alias === short));
const groups = ucdRows('PropertyValueAliases').filter(row => row[0] === 'sc')
    .map(([, ...aliases]) => ({aliases: [...new Set(aliases)], ranges: [[], []]}));
const ids = new Map(groups.flatMap(({aliases}, id) => aliases.map(alias => [alias, id])));
function scriptId(name) {
    assert.ok(ids.has(name), name);
    return ids.get(name);
}
function interval(wire) {
    const [lo, hi = lo] = wire.split('..').map(n => parseInt(n, 16));
    assert.ok(lo <= hi && hi < END, wire);
    return [lo, hi];
}
function append(list, lo, hi) {
    if (list.at(-1)?.[1] === lo - 1) list.at(-1)[1] = hi;
    else list.push([lo, hi]);
}

// The @missing rule is Unknown for Script and {Script} for Script_Extensions.
// An explicit extension row replaces the default set; it does not add to it.
const script = new Uint8Array(END).fill(scriptId('Unknown'));
assert.ok(groups.length <= 256);
for (const [wire, name] of ucdRows('Scripts')) {
    const [lo, hi] = interval(wire);
    script.fill(scriptId(name), lo, hi + 1);
}
const extensions = new Array(END);
for (const [wire, names] of ucdRows('ScriptExtensions')) {
    const [lo, hi] = interval(wire);
    extensions.fill(names.split(/\s+/).map(scriptId), lo, hi + 1);
}
for (let cp = 0; cp < END; cp++) {
    const id = script[cp];
    append(groups[id].ranges[0], cp, cp);
    if (extensions[cp]) {
        for (const member of extensions[cp]) append(groups[member].ranges[1], cp, cp);
    } else append(groups[id].ranges[1], cp, cp);
}

// Scan all code points in fixed-width strings. Split the surrogate halves
// into separate strings so that each half is tested as a lone unit.
const alphabet = [0, 0xd800, 0xdc00, 0xe000, 0x10000, END].slice(0, -1)
    .map((lo, i, starts) => [lo, lo < 0x10000 ? 1 : 2,
        Array.from({length: (starts[i + 1] ?? END) - lo}, (_, n) => point(lo + n)).join('')]);
function accepts(source) {
    try {
        new RegExp(source, 'u');
        return true;
    } catch (error) {
        assert.ok(error instanceof SyntaxError, source);
        return false;
    }
}
// The UCD also lists the unassigned Hrkt value. The pinned Node rejects
// both of its aliases, so verify rejection instead of emitting an empty set.
const rejected = [];
const scripts = groups.filter(group => {
    const assigned = group.ranges.some(ranges => ranges.length !== 0);
    group.aliases = group.aliases.filter(alias => {
        const names = properties.flat().map(prefix => `${prefix}=${alias}`);
        const supported = accepts(pattern(names[0]));
        for (const name of names) assert.equal(accepts(pattern(name)), supported, name);
        if (!supported) {
            assert.ok(!assigned, alias);
            rejected.push(...names.map(name => pattern(name)));
        }
        return supported;
    });
    return group.aliases.length !== 0;
});
for (const {aliases: [short], ranges} of scripts) {
    for (const [i, [property]] of properties.entries()) {
        const source = pattern(`${property}=${short}`);
        const actual = [];
        for (const [base, width, text] of alphabet) {
            for (const {index, 0: value} of text.matchAll(new RegExp(source, 'gu'))) {
                append(actual, base + index / width, base + (index + value.length) / width - 1);
            }
        }
        assert.deepEqual(actual, ranges[i], source);
    }
}

function generateTable() {
    const output = [
        '// Generated with tests/fixtures/utf16_scripts.mjs --table.',
        '// Unicode 17.0; see docs/licenses/unicode-data.txt.',
        '',
        'pub(super) const ALIASES: &[(&str, u8)] = &[',
    ];
    const aliases = scripts.flatMap(({aliases}, id) => aliases.map(alias => [alias, id]));
    aliases.sort(([a], [b]) => a < b ? -1 : Number(a > b));
    for (const [alias, id] of aliases) output.push(`    ("${alias}", ${id}),`);
    output.push('];', '', '// Each script has a pair of slices: Script, then Script_Extensions.',
        '// Offsets are into RANGES, with an exclusive end. Identical slices share storage.',
        '#[rustfmt::skip]', 'pub(super) const SLICES: &[[(u16, u16); 2]] = &[');
    const store = [];
    const seen = new Map();
    function slice(ranges) {
        const key = JSON.stringify(ranges);
        if (!seen.has(key)) {
            const from = store.length;
            store.push(...ranges);
            assert.ok(store.length <= 0xffff);
            seen.set(key, `(${from}, ${store.length})`);
        }
        return seen.get(key);
    }
    for (const {aliases: [short], ranges} of scripts) {
        output.push(`    [${ranges.map(slice).join(', ')}], // ${short}`);
    }
    output.push('];', '', '#[rustfmt::skip]', 'pub(super) const RANGES: &[(u32, u32)] = &[');
    const pairs = store.map(([lo, hi]) => `(0x${hex(lo)}, 0x${hex(hi)})`);
    for (let i = 0; i < pairs.length; i += 4) output.push(`    ${pairs.slice(i, i + 4).join(', ')},`);
    return output.concat('];', '').join('\n');
}

async function generateFixture() {
    const root = mkdtempSync(join(tmpdir(), 'search-scripts-'));
    try {
        const {load, pins} = pinnedModules(resolve(archives), root, {offline: true});
        for (const [name, version] of [['search', '6.7.3'], ['state', '6.7.6'], ['view', '6.44.0']]) {
            assert.equal(pins.get(`@codemirror/${name}`).version, version);
        }
        const {Text} = await load('@codemirror/state');
        const {RegExpCursor} = await load('@codemirror/search');
        return capture(Text, RegExpCursor);
    } finally {
        rmSync(root, {recursive: true, force: true});
    }
}

function capture(Text, RegExpCursor) {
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
    for (const {aliases, ranges} of scripts) {
        // Sample both sides of every transition for this script, plus fold
        // groups that cross script boundaries. See the full check above.
        const points = new Set([0x41, 0x6b, 0x212a, 0x345, 0x3b9, 0x1fbe, 0x10ffff]);
        for (const [lo, hi] of ranges.flat()) {
            for (const cp of [lo - 1, lo, hi, hi + 1]) {
                if (cp >= 0 && cp < END && (cp < 0xd800 || cp >= 0xe000)) points.add(cp);
            }
        }
        const doc = Text.of([[...points].sort((a, b) => a - b).map(point).join('')]);
        const checks = properties.map(([short, long]) => {
            const sizes = variants.map(([inverse, ignoreCase]) =>
                audit(doc, pattern(`${short}=${aliases[0]}`, inverse), ignoreCase));
            for (const alias of aliases) {
                for (const prefix of [short, long]) {
                    const source = pattern(`${prefix}=${alias}`);
                    assert.equal(audit(doc, source, false), sizes[0], source);
                }
            }
            return sizes.join(',');
        });
        print('audit', aliases.join(','), units(doc.toString()), ...checks);
    }
    for (const name of ['Greek', 'Qaai', 'Script', 'Script_Extensions', 'script=Greek', 'SC=Grek',
        'scx=grek', 'ScriptExtensions=Greek', 'script_extensions=Greek', 'sc=OldItalic', 'sc=Old Italic',
        'sc=Old-Italic', 'sc=Latf', 'sc=Hanb', 'sc=Jpan', 'sc=KatakanaOrHiragana', 'sc=Grek=Latn',
        'sc= Greek', 'scx=', '=Greek', 'gc=Grek', 'sc=Letter']) rejected.push(pattern(name));
    rejected.push(R`[\p{sc=Latn}-z]+`);
    for (const source of rejected) {
        assert.throws(() => hits(Text.of(['a']), source, false), SyntaxError, source);
        print('invalid', source);
    }
    function record(name, lines, source, ignoreCase = false, from = 0, to) {
        const doc = Text.of(lines);
        to ??= doc.length;
        const wire = hits(doc, source, ignoreCase, from, to).map(hit =>
            [hit.from, hit.to, ...Array.from(hit.match, units)].join(':')).join(';');
        print('cursor', name, lines.map(units).join('/'), source, Number(ignoreCase), from, to, wire);
    }
    record('lazy extensions leave a Hiragana point for the suffix', ['カー?ーあいう カー'],
        R`(?<kana>\p{scx=Hira}+?)(\p{sc=Hira})`);
    record('Common wins over an extension and clears the last capture', ['カクー!', 'カーカ'],
        R`(\p{sc=Zyyy}|(\p{scx=Kana}))+`);
    record('extensions replace Common and Inherited, not just add new scripts', ['A·ー\u0301\u0345ιa'],
        R`(\p{scx=Common}|\p{scx=Inherited})+|(\p{scx=Greek})+`);
    record('folding crosses a Script boundary', ['A\u0345ι\u1fbeβBKk'],
        R`(?i:(\p{sc=Greek})+)(?-i:(\P{sc=Greek}))`);
    record('u property complements are folded after inversion', ['\u0345ι\u1fbeβA'],
        R`(\P{sc=Greek})+`, true);
    record('negated bracket inverts after folding', ['\u0345ι\u1fbeβA'],
        R`([^\p{sc=Greek}])+`, true);
    record('a class mixes Unicode 17 scripts and General_Category',
        ['A' + point(0x16ea0) + point(0x16ebb) + '!' + point(0x11db0) + '0'],
        R`([\p{sc=Berf}\p{Script_Extensions=Tolong_Siki}\p{gc=Nd}]){2,}`);
    record('right cut turns a supplementary script point into Unknown', ['A𐐀'],
        R`(\p{sc=Unknown})+`, false, 0, 2);
    record('lone low and high are Unknown, unlike a complete pair', ['Latin', '\udc00\ud800𐐀\u0378'],
        R`(\p{scx=Zzzz})+|(\p{Script=Deseret})+`);
    record('range start skips a pair tail and adjacent lone low', ['𐐀\udc00𐐀'],
        R`(\p{Script=Deseret})+`, false, 1);
    record('stored LF and extensions share a multiline window', ['!ーあ', 'ーい?'],
        R`([\n\p{scx=Hira}])+`);
    return rows.concat('').join('\n');
}

if (mode === '--table') process.stdout.write(generateTable());
if (mode === '--fixture') process.stdout.write(await generateFixture());
if (mode === '--check') {
    const table = '../../src/search/utf16/regexp/thompson/property_tables/scripts.rs';
    const fixture = 'utf16_scripts.tsv';
    assert.ok(readFileSync(new URL(table, import.meta.url), 'utf8') === generateTable(), 'regenerate scripts.rs with --table');
    assert.ok(readFileSync(new URL(fixture, import.meta.url), 'utf8') === await generateFixture(), 'regenerate utf16_scripts.tsv with --fixture');
}
