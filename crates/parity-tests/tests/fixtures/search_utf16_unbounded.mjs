// node crates/parity-tests/tests/fixtures/search_utf16_unbounded.mjs <archive-root>
// node crates/parity-tests/tests/fixtures/search_utf16_unbounded.mjs <archive-root> --property-tables
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

const tablesOnly = process.argv[3] === '--property-tables';
assert.equal(process.argv.length, tablesOnly ? 4 : 3, 'provide local npm archives');
const newProperties = [
    ['DECIMAL_NUMBER', 'Decimal_Number'],
    ['GREEK_SCRIPT', 'Script=Greek'],
    ['GREEK_SCRIPT_EXTENSIONS', 'Script_Extensions=Greek'],
    ['EMOJI', 'Emoji'],
];
const archives = resolve(process.argv[2]);
const root = mkdtempSync(join(tmpdir(), 'search-utf16-unbounded-'));
const units = s => Array.from({length: s.length}, (_, i) => s.charCodeAt(i));
const high = '\ud83d', low = '\ude00', pair = high + low;
const R = String.raw;
try {
    const {load, pins} = pinnedModules(archives, root, {offline: true});
    for (const {name, version} of pins.values()) {
        const path = join(archives, name.replace('/', '__'), `${name.split('/').at(-1)}-${version}.tgz`);
        assert(existsSync(path), `missing offline archive: ${path}`);
    }
    const {Text, EditorState, EditorSelection} = await load('@codemirror/state');
    const {RegExpCursor, SearchQuery, findNext, findPrevious, replaceAll, search, setSearchQuery} = await load('@codemirror/search');
    assert.equal(pins.get('@codemirror/search').version, '6.7.3');
    assert.equal(pins.get('@codemirror/state').version, '6.7.6');
    assert.equal(process.versions.unicode, '17.0', 'use Node with Unicode 17.0 data');
    if (tablesOnly) {
        const alphabet = Array.from({length: 0x110000}, (_, point) => {
            return point >= 0xd800 && point <= 0xdfff ? '\uffff' : String.fromCodePoint(point);
        });
        const doc = Text.of([alphabet.join('')]);
        console.log('// Generated with search_utf16_unbounded.mjs --property-tables.');
        console.log('// Unicode 17.0; see docs/licenses/unicode-data.txt.');
        for (const [constant, name] of newProperties) {
            const cursor = new RegExpCursor(doc, `\\p{${name}}+`);
            console.log(`\npub(super) const ${constant}: &[(u32, u32)] = &[`);
            for (const hit of cursor) {
                assert.ok(hit.precise);
                const chars = Array.from(hit.match[0]);
                const start = chars[0].codePointAt(0), end = chars.at(-1).codePointAt(0);
                assert.equal(end - start + 1, chars.length);
                console.log(`    (0x${start.toString(16)}, 0x${end.toString(16)}),`);
            }
            console.log('];');
        }
    } else {
        capture({Text, EditorState, EditorSelection, RegExpCursor, SearchQuery, findNext, findPrevious,
            replaceAll, search, setSearchQuery});
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}

function capture({Text, EditorState, EditorSelection, RegExpCursor, SearchQuery, findNext, findPrevious,
    replaceAll, search, setSearchQuery}) {
    function recordCursor(name, lines, pattern, {from = 0, to, pad, ignoreCase = false} = {}) {
        const input = lines.slice();
        if (pad) input[0] = input[0].slice(0, pad[0]) + 'x'.repeat(pad[1]) + input[0].slice(pad[0]);
        const doc = Text.of(input);
        const range = [from, to ?? doc.length];
        const matches = [];
        for (const {from, to, match, precise} of new RegExpCursor(doc, pattern, {ignoreCase}, ...range)) {
            assert.ok(precise && matches.length <= doc.length, name);
            matches.push([from, to, Array.from(match, s => s === undefined ? null : units(s))]);
        }
        console.log(JSON.stringify({name, lines: lines.map(units), pad, pattern: units(pattern), range, matches,
            ...(ignoreCase ? {ignoreCase} : {})}));
    }

    for (const [name, lines, pattern, from, to, pad] of [
        ['lookahead returns captures beyond the consumed range', ['aaab!aab'], '(?=(a+)(b))a'],
        ['ordered alternatives and lazy captures in lookahead', ['aaa!aa'], '(?=(a|aa)(a+?))a+'],
        ['reverse greedy repetitions split from the right', ['abc abc'], '(?<=([ab]+)([bc]+))c?'],
        ['reverse lazy repetition captures the nearest suffix', ['aaab!ab'], '(?<=(a+?))b'],
        ['negative lookaround leaves failed capture slots unset', ['ab!aab'], '(?<!(aa+))a(?!((?:aa|a)+b))'],
        ['nested lookarounds run in independent directions', ['ababc!abc'], '(?<=((?:ab)+)(?=(c+)))c'],
        ['look captures clear on the last optional iteration', ['abac!abc'], '(?=((a(b)?)+))a+'],
        ['lookbehind reverses capture clearing and order', ['ababc!aabc'], '(?<=((a(b)?)+))c'],
        ['assertions under consuming and empty repeated paths', ['ab!a'], '((?=(a+))a|(?=(b*))|b)+'],
        ['positive assertion captures empty at pair interior', ['k' + pair + 'k'], R`(\B)(?=(a*))(?<=(b*))`],
        ['negative lookbehind interior wins only after the lead fails', ['k' + pair + 'k'], R`\B(?<!.)((?!.)a*)|(.+)z`],
        ['right cut exposes high to lookahead', ['x' + pair + 'y'], R`(?=(\uD83D+)).`, 0, 2],
        ['reverse assertion sees prefix retained on first line', ['x' + pair + pair + 'b'], '(?<=(😀+))b', 5],
        ['lookahead rebuilds after chunk grows', ['a', 'z'], R`a(?=(\s+x*z))`, 0, undefined, [0, 4999]],
        ['captured forward numeric reference consumes nothing', ['aaa'], R`(\2)(a+)`],
        ['captured forward named reference through alternatives', ['aba'], R`(\k<n>)(?:(?<n>a)|(?<n>b))+`],
        ['open named reference inside repeated lookahead', ['aba'], R`(?<n>a(?=(\k<n>b?)))+`],
        ['reverse evaluation leaves the left capture unset at the reference', ['aaab!b'], R`(?<=(a+)\1)b`],
        ['forward reference fails at a pair interior', ['k' + pair + 'k'], R`(\B\2)(a*)|(\B)`],
        ['open reference succeeds at a pair interior', ['k' + pair + 'k'], R`(\B\1a*)|(\B)`],
        ['bounded captured forward reference fails at a pair interior', ['k' + pair + 'k'], R`(\B\2)(a?)|(\B)`],
        ['greedy +', ['aaa'], '(a+)(a)'],
        ['lazy {n,}', ['aaaaa'], '(a{2,}?)(a)'],
        ['greedy * leaves a suffix', ['aaaa'], '(a*)(aa)'],
        ['lazy * leaves the earliest suffix', ['aaaa'], '(a*?)(aa)'],
        ['ambiguous repeat takes the first alternative', ['aab'], '(a|aa)+b'],
        ['greedy nested loop backtracks in priority order', ['aaaa'], '((a+)+)(a)'],
        ['bounded optional capture clears on a later iteration', ['aba'], '(a(b)?)+'],
        ['bounded greedy repeat exits after a failed optional iteration', ['aaab'], '(a+?)(a(b)?){1,3}b?'],
        ['required empty capture is distinct from unset', ['aba'], '(a()|b)+'],
        ['stale empty capture clears at the next iteration start', ['ab'], '(a()|b)+'],
        ['zero count reserves the numbered slot', ['aaa'], '(z){0}(a+)'],
        ['greedy star retries alternatives after a rejected empty iteration', ['aaab'], '(()|a|aa)*b'],
        ['lazy star keeps the first successful consuming alternative', ['aaab'], '(()|aa|a)*?b'],
        ['required plus takes an empty alternative before its optional part', ['!aa'], '(()|a)+'],
        ['required iterations can end with a set empty capture', ['ab'], '((a)|()){2,4}b+'],
        ['greedy bounded iterations retain the last consuming captures', ['aab'], '(()|a){0,2}b+'],
        ['lazy bounded iterations leave input to the suffix', ['aab'], '(()|a){0,2}?a*b'],
        ['optional nullable group leaves its empty capture unset', ['b ab'], '((a)?)?b+'],
        ['rejected empty iteration does not clear the last consuming captures', ['ab'], '((a)?|())+b'],
        ['optional assertion group tries a consuming branch', ['aa'], R`((^)|a)?a+`],
        ['required assertion group can capture empty text', ['a', 'aa'], R`(^){2}a+`],
        ['noncapturing assertion group can be quantified', ['a', 'aa'], R`(?:^){2}(a+)`],
        ['a failed required assertion is not treated as an empty match', ['aa'], R`a+(($)){2}a`],
        ['optional iteration after a required nullable repeat must still advance', ['aaab'], '(((a)?){2}){0,2}b+'],
        ['lazy inner repeat must advance through a greedy outer repeat', ['aaaab'], '((a*?)*)(a)b'],
        ['nested loops share progress and clear skipped captures', ['abaac'], '(((a)?|b)+?)*c'],
        ['empty-only body stops after required iterations', ['ab'], '(){2,}'],
        ['skipped empty-only loops leave captures unset', ['ab'], '()*'],
        ['required non-word boundary is eligible at a pair interior', ['x' + pair + 'a'], R`((\B)|z){2,}`],
        ['optional body consumes a whole pair or the exposed high', ['x' + pair + pair], '(()|.){0,2}z*', 1, 4],
        ['nullable repeats respect the multiline window and stored break', ['a', 'bb'], R`((\n)|a?)*b+`],
        ['last dot iteration captures a whole pair', ['A' + high + pair], '(.)+'],
        ['dot reads lone low as one unit', ['A' + pair + low], '(.)+'],
        ['raw source pair is one repeated atom', [pair + pair], `(${pair})+`],
        ['right cut exposes high', ['A' + pair + 'B'], '(.)+', 1, 2],
        ['start skips the pair tail and subsequent lone low', ['A' + pair + low + 'B'], '(.)+', 2],
        ['lone low is found after a line miss', ['Z', low + 'B'], R`([\uDC00-\uDFFF])+`],
        ['raw high and escaped pair are different atoms', [high + pair + pair], `(${high}+)|(${R`\uD83D\uDE00`}+)`],
        ['braced surrogate escapes do not form a pair', [pair], R`(?:\u{D83D}\u{DE00})+`],
        ['escaped high and non-low escape are separate atoms', [high + 'aa'], R`(\uD83D\u0061+)`],
        ['surrogate range and paired class atom are distinct', [high + pair + pair + 'x' + low], R`([\u{D800}-\u{DFFF}]+)|([\uD83D\uDE00]+)`],
        ['non-word boundary can match at a pair interior', ['x' + pair + 'a'], R`(\B)(a*)`],
        ['ordinary lead beats pair interior', ['x' + pair + 'a'], R`(\B)(a*)|(.+)`],
        ['ordinary pair lead after another hit beats interior', ['x' + pair + 'a'], R`(\B)(a*)|(.)`],
        ['interior fallback waits for lead paths to fail', ['x' + pair + 'a'], R`(\B)(a*)|(.+)z`],
        ['interior fallback loses to longer match from the lead', ['x' + pair + 'az'], R`x|(\B)(a*)|(.+)z`],
        ['JS word characters without folding', ['Kſé' + pair + 'k_'], R`\b(\w+)\b`],
        ['anchors see the CRLF gap and LS/PS', ['A\r\nB\u2028\u2029C', 'D'], R`(^$)|(\w+)`],
        ['hex LF stays linewise', ['A\n', 'B'], R`(\x0A+)`],
        ['escaped LF spans stored break', ['A\n', 'B'], R`(\n+)`],
        ['last whitespace capture spans stored break', ['Z ', ' Q'], R`(\s){1,}`],
        ['JS whitespace includes BOM but not NEL', ['\ufeff\u0085\u00a0'], R`(\s+)`],
        ['ASCII escapes and class literal hyphens', ['a0z-\b\u0000\u001a' + high], R`([\ba-z\d-]+)(\0\cZ)?`],
        ['negated class crosses stored break and captures pair', ['a' + pair, 'b'], '([^a])+'],
        ['linewise start keeps the prefix', ['xA' + pair + 'B'], R`(^B+)|(\bB+)`, 3],
        ['multiline origin stays on clipped low', ['A' + pair + 'B', 'Z'], R`^(B+)|(\n)`, 2],
        ['multiline empty retry rewinds to pair lead', [pair, 'a'], R`(x*)|(\n)`],
        ['stable short match sees only first chunk', ['a', 'b'], R`a(?:[\s\S]*b)?`, 0, undefined, [1, 5000]],
        ['oversized chunk can match past the requested end', ['QZ'], R`(QZ+)|(\n)`, 0, 5001, [0, 5000]],
        ['oversized miss shrinks before the anchor retry', ['QZ'], R`(Q+)$|(\n)`, 0, 5001, [0, 5000]],
    ]) recordCursor(name, lines, pattern, {from, to, pad});

    for (const [name, lines, pattern, options] of [
        ['ASCII literals and escapes capture original units', ['KſksKS kKK sſS'], R`(\x4B\u{53})+|(k+)|(s+)`],
        ['folded class preserves priority and original captures', ['ſkK!İıß'], '([a-z]+?)([A-Z]+)'],
        ['mixed-case range retains punctuation and both letter endpoints', ['ſKZA[\\]^_`azKſ'], '([Z-a]+)'],
        ['negated range excludes both folded aliases across lines', ['aKſS', 'İıß' + pair + 'K'], '([^K-S]+)'],
        ['word shorthand and boundary include the folded aliases', ['Kſé' + pair + 'k_' + low], R`\b(\w+)\b`],
        ['word complement inside class negation includes the folded aliases', ['Kſé ıİ', 'S_K' + pair], R`([^\W]+)`],
        ['word complement excludes aliases but includes isolated surrogates', [high + 'Ké' + low, 'ſ' + pair], R`(\W+)`],
        ['non-word boundary can match only at the pair interior', ['K' + pair + 'ſ'], R`(\B)(k*)`],
        ['word boundaries on each side of the pair but not inside', ['K' + pair + 'ſ'], R`(\b)(?:q*)`],
        ['boundary keeps the folded prefix at a clipped linewise start', ['Kſ s'], R`\b(s+)`, {from: 1}],
        ['Greek sigma retains final and ordinary forms', ['Σσς!́'], '(Σ)+'],
        ['Latin letters use Unicode simple rather than full folding', ['ÉéE\u0301ẞßssİıi'], '(é+)|(ß+)|(i+)'],
        ['range folds a point inside and outside its original endpoints', ['ĀāĂăÆæKλΣσς'], R`([\u0101-\u0102]+)|(Λ+)|(Σ+)`],
        ['complement excludes every member of a matched fold group', ['ÀàZσςΣ' + pair + low], R`([^\u03A0-\u03A9]+)`],
        ['emoji and lone surrogate do not join fold groups', [high + pair + 'É' + low], R`(\uD83D+)|(é+)|(\uDE00+)`],
        ['supplementary folds retain two-unit match and capture offsets', ['𐐀𐐨𐐁𐐩' + high], R`([\u{10401}-\u{10427}]+)|(𐐨+)`],
        ['clipping a supplementary fold does not expose a letter', ['𐐀𐐨'], R`([\u{10400}-\u{10427}]+)`, {to: 3}],
        ['raw Kelvin alias', ['kKK!'], 'K+'],
        ['raw supplementary repeat under ignore-case', [pair + pair + '!'], '😀+'],
        ['class contains original and folded spellings', ['sſS!'], '[sſ]+'],
        ['wide range includes non-ASCII Kelvin alias', ['kKK!'], '[K-K]+'],
        ['negated long s excludes both ASCII spellings', ['aSsſb'], '[^ſ]+'],
        ['escaped sharp s matches capital sharp s but not ss', ['ßẞss'], R`\xDF+`],
        ['fixed-width escaped long s', ['sſS!'], R`\u017F+`],
        ['braced Kelvin alias in a class', ['kKK!'], R`[\u{212A}]+`],
        ['range crossing ASCII includes its folded aliases', ['ſKA\x80!'], R`[\u0041-\u0080]+`],
        ['fixed-width isolated high range under ignore-case', ['\ud800\ud800!'], R`\uD800+`],
        ['two fixed-width escapes join a supplementary unit pair', [pair + pair + '!'], R`\uD83D\uDE00+`],
        ['non-ASCII letters stay outside the regex word class after folding', ['Σσς Éé Kſ'], R`\B(Σ+|é+)|\b(\w+)\b`],
    ]) recordCursor(name, lines, pattern, {...options, ignoreCase: true});

    const wire = changes => changes.toJSON().map(part =>
        Array.isArray(part) ? [part[0], ...part.slice(1).map(units)] : part);
    for (const [action, name, lines, pattern, before, replacement = '', ignoreCase = false] of [
        ['replaceAll', 'replace exact pairs, lone units, and freshly unset groups', ['ab' + high + 'a' + pair + '!' + low], R`(a(b)?([\s\S]))+|([\uDC00-\uDFFF])+`, [7, 2], '[$&][$1][$2][$3][$4]' + high],
        ['replaceAll', 'replace with look captures before and after the match', ['KK' + pair + high + 'k' + pair],
            R`(?<=(k+))(?=(😀+)(x)?).`, [0, 0], '<$01:$2:$3:$12:$$:$&>' + low, true],
        ['replaceAll', 'replace from nested reversed captures', ['ababc!abc'], '(?<=((?:ab)+)(?=(c+)))c', [0, 0], '[$2$1]'],
        ['replaceAll', 'captured forward and open references in repeated groups', ['aaab'], R`(\2)(?<n>a\k<n>)+|(b)`, [0, 0], '[$1][$2][$3]'],
        ['replaceAll', 'replace distinguishes empty from unset captures', ['ab!a'], '(a()|b)+', [0, 0], '[$1][$2]'],
        ['replaceAll', 'replace sees the empty required iteration and the cleared group', ['ab!b'], '((a)|()){2,4}b+', [0, 0], '[$1][$2][$3]'],
        ['replaceAll', 'named repeated captures keep numbered replacement slots', ['ab!a' + high], '(?<outer>a(?<suffix>b)?)+', [0, 0], '[$1][$2][$<outer>]'],
        ['findNext', 'forward scan wraps before a reversed selection', ['aa' + pair + 'X'], 'a+', [5, 4]],
        ['findPrevious', 'reverse scan exposes high at the selection edge', [pair], R`\uD83D+`, [1, 1]],
        ['replaceAll', 'folded replacement keeps alias and pair captures with unset groups', ['Kſ' + pair + 'K' + high, 'ſs'], R`(k(s)?([\s\S]))+|(s+)`, [7, 1], '[$&][$1][$2][$3][$4]' + low, true],
        ['replaceAll', 'folded non-word boundary inserts at the pair interior', ['K' + pair + 'ſ'], R`(\B)(k*)`, [3, 1], '<$1$2>', true],
        ['replaceAll', 'folded Greek and supplementary captures retain original units', ['Σςσ𐐀𐐨' + high], '(Σ)+|(𐐀)+', [4, 1], '[$&][$1][$2]' + low, true],
        ['replaceAll', 'property replacement keeps original and unset captures', ['١\u{11de0}😀🦀' + high, 'Σς'],
            R`(\p{Nd})+|(\p{Emoji})+|(\p{sc=Greek})+`, [6, 1], '[$&][$1][$2][$3]' + low, true],
    ]) {
        const doc = Text.of(lines);
        const query = new SearchQuery({search: pattern, regexp: true, caseSensitive: !ignoreCase, replace: replacement});
        assert.ok(query.valid, name);
        const state = EditorState.create({doc, selection: EditorSelection.single(...before), extensions: [search()]})
            .update({effects: setSearchQuery.of(query)}).state;
        let tx;
        const commands = {replaceAll, findNext, findPrevious};
        assert.ok(commands[action]({state, plugin() { return null; }, dispatch(spec) { tx = state.update(spec); }}), name);
        const inverse = tx.changes.invert(doc);
        assert.ok(inverse.apply(tx.newDoc).eq(doc), name);
        const {anchor, head} = tx.state.selection.main;
        console.log(JSON.stringify({action, name, lines: lines.map(units), pattern: units(pattern), before,
            replacement: units(replacement), selection: [anchor, head], result: tx.newDoc.toJSON().map(units),
            changes: wire(tx.changes), inverse: wire(inverse), ...(ignoreCase ? {ignoreCase} : {})}));
    }

    for (const [name, lines, pattern, options] of [
        ['named group repeat', ['aaa'], '(?<run>a+)(?<last>a)'],
        ['repeated names on disjoint alternatives', ['aabb!abc'], '(?:(?<run>a+)|(?<run>b+))+'],
        ['nested names clear in each repeat', ['aba'], '(?<outer>a(?<inner>b)?)+'],
        ['non-ASCII and escaped names with exact unit captures', [high + pair + low], R`(?<π>.)(?<\u006b>.)+`],
        ['supplementary capture identifier and ignore-case', ['KkK!'], '(?<𐐀>k)+', {ignoreCase: true}],
    ]) recordCursor(name, lines, pattern, options);
    for (const pattern of [
        '(?<same>a+)(?<same>b)', R`(?<same>a+)(?<\u0073ame>b)`, '(?<1bad>a+)', '(?<😀>a+)',
        '(?<same>(?:(?<same>a+)|b))',
    ]) {
        assert.equal(new SearchQuery({search: pattern, regexp: true}).valid, false);
        console.log(JSON.stringify({invalidNamedCapture: units(pattern)}));
    }

    for (const [name, lines, pattern, options] of [
        ['scoped case leaves adjacent atoms exact', ['KkKSs!Kkks'], '(?i:(k)+)(S+)'],
        ['scoped case off within ignore-case with restored outer folding', ['kKKss!KKKſS'], '(?-i:(K)+)(s+)', {ignoreCase: true}],
        ['nested case switches inside classes and word boundaries', ['Kſ Ss Σς'], R`(?i:\b([ks]+)(?-i:\b))|([Σ]+)`],
        ['local dot-all crosses stored and content breaks', ['A\rB', 'C\u2028D' + high], R`(?s:(.)+)\n?|Z`],
        ['local dot-all off then on with greedy priority', ['aa', 'bb\u2029c'], R`(?s:(?-s:(.)+)\n(.+))`],
        ['local multiline off anchors against the whole window', ['aa', 'aa\u2028aa', 'aaaa'], R`(?-m:^(a+)$)|^(a+)\n?`],
        ['local multiline restores enclosing disabled flag', ['aa', 'aaa', 'bb'], R`(?-m:^(?m:(a+)$)\n(aa+)$)|^(b+)`],
        ['scoped word boundary may match inside a pair', ['K' + pair + 'ſ'], R`(?i:(\B)(k*))`],
        ['nullable named alternatives clear numbered slots in a folded scope', ['KſK!'], '(?i:(?:(?<mark>)|(?<run>k)|(?<run>s)){2,})'],
        ['scoped assertion quantified through a group', ['aa', 'aaa'], R`(?-m:(?<start>^)){1,}a+\n?`],
        ['literal high surrogate remains unchanged in a folded scope', [high + pair + 'Σς' + low], `(?i:(${high}+)|(Σ)+)(?-i:(${low})*)`],
        ['word class expansion after a closed case-insensitive scope', ['ſaK!s'], R`((?i:a)|\w)+`],
        ['previous word class is not expanded by a later case scope', ['ſaK!s'], R`(\w|(?i:a))+`],
        ['opening a new ordinary group resets word expansion', ['aſ aK aK'], R`(?i:a)(\w)+`],
        ['closing an ordinary wrapper keeps the most recent expansion', ['aſ aK aK'], R`((?i:a))x*\w+`],
        ['a following scoped group resets word expansion', ['aſ aK aK'], R`(?i:a)(?s:)\w+`],
        ['word boundaries use effective case, not class expansion flags', ['aſK aKſ a!'], R`(?i:a)\b\w+|(?i:a)\B\w+`],
        ['word sets inside classes keep the last scope expansion', ['aſK!aK aſ'], R`(?i:a)[^\W]+`],
        ['locally disabled expansion leaves bracket terms exact', ['aKſ!akK aS'], R`(?i:(?-i:a)[k\w]+)|(?i:(?-i:a)k+)`],
        ['folding after an unexpanded complement includes the k and s groups', ['aKkſKsS!x aKb aſ'], R`(?i:(?-i:a)\W+)`],
        ['unexpanded complement inside a bracket does not fold', ['aKkſKsS!x aKb aſ'], R`(?i:(?-i:a)[\W]+)`],
        ['global case and a disabled nested scope', ['aſK!aK aſ'], R`(?-i:a)\w+|(?-i:a)[\w]+`, {ignoreCase: true}],
    ]) recordCursor(name, lines, pattern, options);
    for (const pattern of ['(?i-i:a+)', '(?-:a+)', '(?ii:a+)', '(?u:a+)', '(?im--s:a+)']) {
        assert.equal(new SearchQuery({search: pattern, regexp: true}).valid, false);
        console.log(JSON.stringify({invalidScopedFlags: units(pattern)}));
    }

    for (const pattern of [R`^*a+`, R`$?a+`, R`\b{2}a+`, R`\B{0}a+`]) {
        assert.throws(() => new RegExp(pattern, 'mu'), SyntaxError);
        assert.equal(new SearchQuery({search: pattern, regexp: true}).valid, false);
        console.log(JSON.stringify({invalidQuantifiedAssertion: units(pattern)}));
    }

    for (const [name, lines, pattern, options] of [
        ['ASCII property exact units', ['éa0Z~\u007f' + high + pair + low], R`(\p{ASCII})+`],
        ['ASCII complement includes lone units and full pairs', ['éaK' + high + pair + low], R`(\P{ASCII})+`],
        ['folded ASCII property expands the Kelvin and long s groups', ['İıKſKé' + low], R`(\p{ASCII})+`, {ignoreCase: true}],
        ['folded ASCII complement includes all members of both groups', ['İaKſKskSé' + low], R`(\P{ASCII})+`, {ignoreCase: true}],
        ['negated folded positive property excludes folded aliases', ['KſKéa' + low], R`([^\p{ASCII}])+`, {ignoreCase: true}],
        ['negated folded complement excludes the full aliased sets', ['KſKsSéa??' + low], R`([^\P{ASCII}])+`, {ignoreCase: true}],
        ['property term joins literal terms inside a class', ['ＦA-f9K:d0z' + pair], R`([\p{AHex}-])+`],
        ['hex complement preserves fullwidth forms', ['Aa０x9' + high + pair], R`(\P{ASCII_Hex_Digit})+`],
        ['surrogate category accepts isolated units and not a pair', [high + pair + low], R`(\p{gc=Surrogate})+`],
        ['surrogate category complement excludes isolated units', [high + pair + low + 'é'], R`(\P{General_Category=Cs})+`],
        ['right-clipped pair is a surrogate', ['A' + pair + 'Z'], R`(\p{Cs})+`, {from: 1, to: 2}],
        ['Any accepts all code points across stored and content breaks', [high + '\u2028', '\r' + pair + low], R`(\p{Any})+\n?`],
        ['Any complement never consumes', ['é' + high + pair], R`(\P{Any})+|\p{Surrogate}+`],
        ['White_Space property excludes BOM and accepts NEL', ['\ufeff\u0085\t', '\u00a0\u2028Z'], R`(\p{WSpace})+\n?`],
        ['white space complement excludes the exact property, not the JS shorthand', ['\ufeff\u0085\u00a0' + low], R`(\P{space})+`],
        ['scoped property inside a class respects the last group entry', ['aK aſ aK'], R`(?i:(?-i:a)[\p{ASCII}]+)`],
        ['scoped property outside a class uses only semantic flags', ['aK aſ aK'], R`(?i:(?-i:a)\p{ASCII}+)`],
        ['decimal aliases retain the last captured digit', ['a１٢३0' + high + '9'], R`(\p{gc=digit})+`],
        ['Greek script and script extensions distinguish a shared mark', ['Σ\u0345ς K'], R`(\p{sc=Grek})+|(\p{scx=Grek})+`],
        ['Greek script complement folds after negation', ['Σ\u0345ς K'], R`(\P{Script=Grek})+`, {ignoreCase: true}],
        ['Emoji repeats read scalar pairs but not lone halves', ['a😀🦀' + high + '9#'], R`(\p{Emoji})+`],
        ['Emoji inside a negated class accepts lone halves', [high + '😀é' + low], R`([^\p{Emoji}])+`],
    ]) recordCursor(name, lines, pattern, options);
    for (const pattern of [R`[\p{ASCII}-z]+`, R`[a-\p{Cs}]+`, R`\p{ascii}+`, R`\p{gc=ASCII}+`, R`\p{}+`,
        R`\p{sc=greek}+`, R`\p{Greek}+`, R`\p{decimal_number}+`, R`\p{Emoji=Yes}+`]) {
        assert.equal(new SearchQuery({search: pattern, regexp: true}).valid, false);
        console.log(JSON.stringify({invalidProperty: units(pattern)}));
    }

    // The separators between surrogate blocks prevent a high and low from joining.
    const universe = [];
    for (let point = 0; point <= 0x10ffff; point++) {
        if (point === 0xdc00) universe.push('\uffff');
        universe.push(String.fromCodePoint(point));
    }
    // Every ASCII literal is a subset of the ASCII range under the same fold.
    // Find that union across the full alphabet, then check each exact operand.
    const alphabet = universe.join('');
    const candidates = alphabet.match(/[\x00-\x7f]/giu);
    const asciiFold = Array.from({length: 128}, (_, point) => {
        const literal = new RegExp('^\\x' + point.toString(16).padStart(2, '0') + '$', 'iu');
        return candidates.filter(s => literal.test(s)).map(s => s.codePointAt(0));
    });
    console.log(JSON.stringify({asciiFold}));
    const doc = Text.of([alphabet]);
    for (const name of ['Any', 'ASCII', 'AHex', 'Cs', 'WSpace', ...newProperties.map(([, name]) => name)]) {
        for (const prefix of ['p', 'P']) {
            for (const ignoreCase of [false, true]) {
                const pattern = `\\${prefix}{${name}}+`;
                const hits = Array.from(new RegExpCursor(doc, pattern, {ignoreCase}), ({from, to, precise}) => {
                    assert.ok(precise);
                    return [from, to];
                });
                console.log(JSON.stringify({propertySweep: pattern, ignoreCase, hits}));
            }
        }
    }
}
