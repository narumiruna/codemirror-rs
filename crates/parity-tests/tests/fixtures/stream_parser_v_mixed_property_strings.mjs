// node crates/parity-tests/tests/fixtures/stream_parser_v_mixed_property_strings.mjs <pinned-archive-dir>
// Add --modifier-bases or --basic-emoji-parts to print the corresponding Unicode 17 ranges.
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.versions.node, '26.10.0');
assert.equal(process.versions.v8, '14.6.202.34-node.34');
assert.equal(process.versions.unicode, '17.0');
function codePointRanges(predicate) {
    const ranges = [];
    for (let code = 0; code <= 0x10ffff; code++) {
        if (!predicate(String.fromCodePoint(code))) continue;
        const prior = ranges.at(-1);
        if (prior?.[1] + 1 === code) prior[1] = code;
        else ranges.push([code, code]);
    }
    return ranges;
}
const count = ranges => ranges.reduce((n, [from, to]) => n + to - from + 1, 0);
if (process.argv[3] === '--modifier-bases') {
    const sequence = /^\p{RGI_Emoji_Modifier_Sequence}$/v;
    const tones = Array.from({length: 5}, (_, i) => String.fromCodePoint(0x1f3fb + i));
    const ranges = codePointRanges(base => {
        const matches = tones.filter(tone => sequence.test(base + tone)).length;
        if (matches === 0) return false;
        assert.equal(matches, tones.length, base);
        return true;
    });
    assert.equal(count(ranges), 133);
    console.log(JSON.stringify(ranges));
    process.exit(0);
}
if (process.argv[3] === '--basic-emoji-parts') {
    const basic = /^\p{Basic_Emoji}$/v;
    const selector = '\ufe0f';
    const one = /^[\p{Emoji_Presentation}--\p{Regional_Indicator}]$/v;
    const base = /^[[\p{Emoji}--\p{Emoji_Presentation}]--[\x23\x2a0-9]]$/v;
    const singletons = codePointRanges(text => {
        const expected = basic.test(text);
        assert.equal(one.test(text), expected, text);
        return expected;
    });
    const variants = codePointRanges(text => {
        const expected = basic.test(text + selector);
        assert.equal(base.test(text), expected, text);
        assert.ok(!expected || !basic.test(text));
        return expected;
    });
    assert.equal(basic.test(selector), false);
    assert.equal(count(singletons), 1193);
    assert.equal(count(variants), 207);
    console.log(JSON.stringify([singletons, variants]));
    process.exit(0);
}
const root = mkdtempSync(join(tmpdir(), 'stream-v-mixed-property-strings.'));
try {
    const name = '@codemirror/streamparser';
    const modules = pinnedModules(resolve(process.argv[2]), root, {offline: true});
    assert.equal(modules.pins.get(name).version, '6.0.0');
    // Checks the manifest's SHA-512 for this archive and its dependencies before import.
    const {StringStream} = await modules.load(name);
    const R = String.raw;
    const units = text => Array.from({length: text.length}, (_, i) => text.charCodeAt(i));
    function capture(source, flags, text, pos = 0, lastIndex = 0, consume = true) {
        const input = {source: units(source), flags, text: units(text), pos, lastIndex, consume};
        let regex;
        try {
            regex = new RegExp(source, flags);
        } catch (error) {
            if (!(error instanceof SyntaxError)) throw error;
            console.log(JSON.stringify({...input, invalid: true}));
            return;
        }
        const stream = new StringStream(text, 4, 2);
        stream.start = stream.pos = pos;
        regex.lastIndex = lastIndex;
        const match = stream.match(regex, consume);
        const result = match && (regex.global ? match.map(units) : {
            captures: [...match].map(value => value == null ? null : units(value)),
            index: match.index,
            indices: [...match.indices],
            namedIndices: Object.entries(match.indices.groups ?? {}),
        });
        console.log(JSON.stringify({...input, result, end: stream.pos, lastAfter: regex.lastIndex, current: units(stream.current())}));
    }

    const families = [
        [R`[\P{Ll}\q{kk|K|}]`, ['', 'A', 'a', 'k', 'K', 'K', 'kK', 'KK', '!', '🦀', '\ud800']],
        [R`[\p{ASCII}\q{ks|K|}]`, ['', 'K', 'ſ', 'K', 'k', 'kS', 'Kſ', '\x80', '\n']],
        [R`[\p{Ll}&&\q{A|a|K|KK|}]`, ['', 'a', 'A', 'k', 'K', 'K', 'kk']],
        [R`[\q{K|ſ|a|K|}&&\p{ASCII}]`, ['', 'K', 'k', 'K', 'S', 's', 'ſ', 'a', 'A']],
        [R`[\q{a|ab|abc|}--\p{Ll}]`, ['', 'a', 'A', 'ab', 'Ab', 'ABC', 'x']],
        [R`[\p{Ll}--\q{A|K|KK|}]`, ['', 'a', 'A', 'k', 'K', 'K', 'kk', 'Σ', 'ς']],
        [R`[[\P{Ll}\q{abc|AB|a|}]&&[\q{ABC|ab|A|}\p{Nd}]]`, ['', 'a', 'A', 'ab', 'AB', 'ABC', 'abc', '1']],
        [R`[[\P{Ll}\q{ab|a|}]--[\q{a|AB}\d]--\p{Zs}]`, ['', 'a', 'A', 'ab', 'AB', '1', '!', ' ']],
        [R`[^[\P{Ll}\q{a|ab|}]&&\p{Ll}]`, ['', 'a', 'A', 'ab', 'k', 'K', '🦀', '\udc00']],
        [R`[^\p{Ll}--[\P{ASCII}\q{A|ab|}]]`, ['', 'a', 'A', 'k', 'K', 'ſ', 'Σ', '🦀', 'ab']],
        [R`[\P{Ll}\q{ΣK|𐐀b|𐐀|\uD800x|}]`, ['', 'ΣK', 'ςK', '𐐨B', '𐐀b', '𐐀', '𐐨', '\ud800x', '\ud800', '\udc00']],
        [R`[\p{Surrogate}\q{\u{d83e}\u{dd80}|}]`, ['', '🦀', '\ud83e', '\udd80']],
        [R`[\p{Any}&&\q{\u{d83e}\u{dd80}|}]`, ['', '🦀', '\ud83e', '\udd80']],
        [R`[\p{Any}&&\q{\uD83E\uDD80|}]`, ['', '🦀', '\ud83e', '\udd80']],
        [R`[\p{Ll}&&\q{\uD801\uDC00}]`, ['𐐀', '𐐨', '\ud801', '\udc00']],
        [R`[[\uD83E\uDD80-\uD83E\uDD82]&&\p{Any}]`, ['🦀', '🦁', '🦂', '🦃', '\udd80']],
        [R`[\p{RGI_Emoji}--\q{\uD83E\uDD80|}]`, ['', '🦀', '👩‍💻', '\ud83e']],
        [R`[\q{\uD83E\uDD80x|\u{d83e}\u{dd80}y|}\p{ASCII}]`, ['', '🦀x', '🦀X', '🦀y', 'x']],
        [R`[[\p{ASCII}&&\q{K|ſ|ab|}][\q{ab|abc|}--[A-Z]]\s]`, ['', 'K', 'k', 's', 'ab', 'AB', 'abc', '\n']],
        // Unicode properties of strings in union, intersection, and subtraction.
        [R`[\p{RGI_Emoji}\q{ab|}]`, ['', 'ab', 'AB', '🦀', '👩‍💻', '🇦', '\ud800']],
        [R`[\p{Basic_Emoji}&&\q{🦀|©️|©|ab|}]`, ['', '🦀', '©️', '©', 'ab']],
        [R`[\p{RGI_Emoji}--\q{🦀|🇺🇳}]`, ['🦀', '🇺🇳', '🇫🇷', '👩‍💻']],
        [R`[\q{🦀|🇺🇳|ab|}--\p{RGI_Emoji}]`, ['', '🦀', '🇺🇳', 'ab', 'AB']],
        [R`[[\p{Emoji_Keycap_Sequence}\q{ab|}]&&\q{1️⃣|AB|}]`, ['', '1️⃣', '2️⃣', 'AB', 'ab']],
        [R`[\p{RGI_Emoji}\P{Ll}]`, ['a', 'A', 'K', '🦀', '👩‍💻', '\ud800']],
        [R`[[\p{Basic_Emoji}\p{Any}]--\p{Basic_Emoji}]`, ['a', '🦀', '©️', '🇦']],
        [R`[\p{Basic_Emoji}&&\p{Emoji_Presentation}]`, ['🦀', '🇦', '©️']],
        [R`[^[\p{RGI_Emoji}\q{ab}]&&\p{ASCII}]`, ['a', '🦀', '\udc00']],
    ];
    for (const [atom, texts] of families) {
        for (const flags of ['dv', 'div']) {
            for (const text of texts) capture(`^(${atom})$`, flags, text);
        }
    }

    for (const args of [
        // Longest, singleton, and empty branches must all remain available to backtracking.
        [R`^(?<choice>[\p{ASCII}\q{abc|ab|}])(?<tail>.*)$`, 'div', 'ABC!'],
        [R`^(?<choice>[\p{ASCII}\q{abc|ab|}])(?<tail>c.*)$`, 'div', 'ABC!'],
        [R`^(?<choice>[\p{ASCII}\q{abc|ab|}])(?<tail>bc.*)$`, 'div', 'ABC!'],
        [R`^(?<choice>[\p{ASCII}\q{abc|ab|}])(?<tail>abc.*)$`, 'div', 'ABC!'],
        [R`^([\P{Ll}\q{ab|}]{1,3})B$`, 'div', 'ABABB'],
        [R`^([\P{Ll}\q{ab|}]*?)B`, 'div', 'ABB'],
        [R`^([\p{ASCII}&&\q{ab|}])?(.)$`, 'div', '🦀'],
        [R`^((?i:[\P{Ll}\q{ab|}]))(?-i:[\P{Ll}\q{ab|}])$`, 'dv', 'ABA'],
        [R`^((?-i:[\P{Ll}\q{ab|}]))(?i:[\P{Ll}\q{ab|}])$`, 'div', 'AAB'],
        [R`^(?=[\P{ASCII}\q{ab|}])(?<rest>.*)$`, 'div', 'AB'],
        [R`^.*(?<=(?<choice>[\p{Ll}\q{ab|}]))!$`, 'div', 'AB!'],
        [R`^.*(?<=(?<choice>[\p{Ll}\q{ab|}]))!$`, 'div', '1!'],
        [R`^.*(?<!(?<choice>[\P{Ll}\q{ab}]))!$`, 'div', 'A!'],
        [R`^.*(?<!(?<choice>[\P{Ll}\q{ab}]))!$`, 'div', 'AB!'],
        [R`^.(?<=.(?=([\P{Ll}\q{ab|}])))AB$`, 'div', '1AB'],
        [R`([\P{Ll}\q{ab|}])`, 'divy', '🦀AB!', 2, 0],
        [R`([\P{Ll}\q{ab|}])`, 'divy', '🦀AB!', 2, 2, false],
        [R`([\P{Ll}\q{ab|}])`, 'divy', '🦀AB!', 2, 4],
        [R`[\P{Ll}\q{ab|}]`, 'divg', '!AB🦀x\ud800', 1, 99],
        [R`[\p{Ll}&&\q{a|ab|}]`, 'divgy', '!aA!', 1, 99],
        [R`([\P{Ll}\q{ab}])`, 'div', 'xAB'],
        [R`([\p{ASCII}&&\q{a|ab}])`, 'div', '!a'],
        // Prefer the longest string, but keep shorter, singleton and empty choices.
        [R`^(?<choice>[\p{Basic_Emoji}\q{©️x|©|}])(?<tail>.*)$`, 'dv', '©️x!'],
        [R`^(?<choice>[\p{Basic_Emoji}\q{©️x|©|}])(?<tail>x.*)$`, 'div', '©️x!'],
        [R`^(?<choice>[\p{Basic_Emoji}\q{©️x|©|}])(?<tail>️x.*)$`, 'dv', '©️x!'],
        [R`^(?<choice>[\p{Basic_Emoji}\q{©️x|©|}])(?<tail>©.*)$`, 'div', '©️x!'],
        [R`^.*(?<=(?<choice>[[\p{Basic_Emoji}&&\p{Ll}]\q{ab|}]))!$`, 'div', 'AB!'],
        [R`^.*(?<=(?<choice>[\p{RGI_Emoji}&&\p{Emoji_Presentation}]))!$`, 'div', '🦀!'],
        [R`^.*(?<=(?<choice>[\p{Emoji_Keycap_Sequence}]))!$`, 'dv', '1️⃣!'],
        [R`^.*(?<=(?<choice>\p{Emoji_Keycap_Sequence}))!$`, 'dv', '1️⃣!'],
        [R`^.*(?<=(?<choice>\p{Emoji_Keycap_Sequence}{2}))!$`, 'div', 'a1️⃣#️⃣!'],
        [R`^.*(?<=(?<choice>\p{RGI_Emoji_Tag_Sequence}))!$`, 'dv', '\u{1f3f4}\u{e0067}\u{e0062}\u{e0073}\u{e0063}\u{e0074}\u{e007f}!'],
        [R`^.*(?<=(?<choice>[\p{Emoji_Keycap_Sequence}\q{az|}]))!$`, 'div', 'Z1️⃣!'],
        [R`^.*(?<=(?<choice>[\p{Emoji_Keycap_Sequence}\q{az|}]))!$`, 'div', 'AZ!'],
        [R`^.*(?<=(?<choice>[\p{Emoji_Keycap_Sequence}--\q{0️⃣}]))!$`, 'dv', '0️⃣!'],
        [R`^.*(?<=(?<choice>[\p{Emoji_Keycap_Sequence}--\q{0️⃣}]))!$`, 'dv', '#️⃣!'],
        [R`^.*(?<![\p{Emoji_Keycap_Sequence}\q{*️⃣x}])!$`, 'div', '*️⃣!'],
        [R`^.*(?<=(?<choice>[\p{RGI_Emoji_Tag_Sequence}]))!$`, 'dv', '\u{1f3f4}\u{e0067}\u{e0062}\u{e0065}\u{e006e}\u{e0067}\u{e007f}!'],
        [R`^.*(?<=(?<choice>[\p{RGI_Emoji_Tag_Sequence}\q{ab|}]))!$`, 'div', '\u{1f3f4}\u{e0067}\u{e0062}\u{e0077}\u{e006c}\u{e0073}\u{e007f}!'],
        [R`([\p{RGI_Emoji}\q{ab|}])`, 'divy', '🦀AB!', 2, 0, false],
        [R`[\p{RGI_Emoji}\q{ab|}]`, 'dvg', '!ab🦀\ud800', 1, 99],
        [R`^((?i:[[\p{Basic_Emoji}\q{ab}]&&\q{AB|©️}]))(?-i:[[\p{Basic_Emoji}\q{ab}]&&\q{AB|©️}])$`, 'dv', 'AB©️'],
    ]) capture(...args);

    const keycaps = R`^.*(?<=(?<choice>[\p{Emoji_Keycap_Sequence}]))!$`;
    for (const key of '#*0123456789a') {
        capture(keycaps, 'div', `${key}\ufe0f\u20e3!`);
        capture(keycaps, 'dv', `${key}\u20e3!`);
    }
    const tagFlags = R`^.*(?<=(?<choice>[\p{RGI_Emoji_Tag_Sequence}]))!$`;
    for (const tag of ['gbeng', 'gbsct', 'gbwls', 'gbirl', 'gb', 'gbengu']) {
        const flag = '\u{1f3f4}' + [...tag].map(ch => String.fromCodePoint(0xe0000 + ch.charCodeAt(0))).join('');
        capture(tagFlags, 'dv', flag + '\u{e007f}!');
        capture(tagFlags, 'div', flag + '!');
    }

    const flagProperty = R`\p{RGI_Emoji_Flag_Sequence}`;
    for (const flags of ['dv', 'div']) {
        // JP is valid, PJ is not, and a single regional indicator is not a flag.
        for (const atom of [flagProperty, `[${flagProperty}]`]) {
            for (const text of ['🇯🇵!', '🇵🇯!', '🇯!']) {
                capture(`^.*(?<=(?<choice>${atom}))!$`, flags, text);
            }
        }
        capture(`^.*(?<=(?<choice>${flagProperty}{2}))!$`, flags, '🇯🇵🇺🇸!');
        capture(`^.*(?<!(?<choice>${flagProperty}))!$`, flags, '🇯🇵!');
        capture(`^.*(?<!(?<choice>${flagProperty}))!$`, flags, '🇵🇯!');
        const difference = R`[${flagProperty}--\q{🇯🇵}]`;
        capture(`^.*(?<=(?<choice>${difference}))!$`, flags, '🇯🇵!');
        capture(`^.*(?<=(?<choice>${difference}))!$`, flags, '🇺🇸!');
        const intersection = R`[[${flagProperty}\q{ab}]&&\q{🇯🇵|🇵🇯|AB}]`;
        capture(`^.*(?<=(?<choice>${intersection}))!$`, flags, '🇯🇵!');
        capture(`^.*(?<=(?<choice>${intersection}))!$`, flags, 'AB!');
        capture(`(?<=(?<choice>${flagProperty}))!`, `${flags}y`, '🦀🇯🇵!', 2, 4, false);
    }

    const basic = R`\p{Basic_Emoji}`;
    for (const flags of ['dv', 'div']) {
        for (const atom of [basic, `[${basic}]`]) {
            for (const text of ['©️!', '©!', '️©!', '✈️!', '😀!', '🇦!', '7️!', '#️!', '🫠️!', '\ud800!']) {
                capture(`^.*(?<=(?<choice>${atom}))!$`, flags, text);
            }
        }
        capture(`^.*(?<=(?<choice>${basic}{2}))!$`, flags, '©️😀!');
        capture(`^.*(?<=(?<choice>${basic}{2}))!$`, flags, '😀©️!');
        capture(`^.*(?<!(?<choice>${basic}))!$`, flags, '©️!');
        capture(`^.*(?<!(?<choice>${basic}))!$`, flags, '©!');
        capture(`(?<=(?<choice>${basic}))!`, `${flags}y`, '😀©️!', 2, 2, false);
    }

    const modifiers = R`\p{RGI_Emoji_Modifier_Sequence}`;
    for (const flags of ['dv', 'div']) {
        for (const atom of [modifiers, `[${modifiers}]`]) {
            for (const text of ['👍🏻!', '🫱🏿!', '✍🏽!', '👪🏻!', '🏻👍!', '🏻!']) {
                capture(`^.*(?<=(?<choice>${atom}))!$`, flags, text);
            }
        }
        capture(`^.*(?<!(?<choice>${modifiers}))!$`, flags, '👍🏻!');
        capture(`^.*(?<!(?<choice>${modifiers}))!$`, flags, '👪🏻!');
        capture(`^.*(?<=(?<choice>${modifiers}{2}))!$`, flags, '👍🏻✍🏽!');
        capture(`^.*(?<=(?<choice>${modifiers.repeat(4)}))!$`, flags, '👍🏻✍🏽👌🏻✊🏾!');
        capture(`(?<=(?<choice>${modifiers}))!`, `${flags}y`, '🦀👍🏻!', 2, 4, false);
        const union = R`[${modifiers}\q{ab|}]`;
        capture(`^.*(?<=(?<choice>${union}))!$`, flags, '👍🏻!');
        capture(`^.*(?<=(?<choice>${union}))!$`, flags, 'AB!');
        capture(`^.*(?<=(?<choice>${union}))!$`, flags, '!');
        const difference = R`[${modifiers}--\q{👍🏻}]`;
        capture(`^.*(?<=(?<choice>${difference}))!$`, flags, '👍🏻!');
        capture(`^.*(?<=(?<choice>${difference}))!$`, flags, '👍🏼!');
        const intersection = R`[${modifiers}&&\q{👍🏻|👪🏻}]`;
        capture(`^.*(?<=(?<choice>${intersection}))!$`, flags, '👍🏻!');
        capture(`^.*(?<=(?<choice>${intersection}))!$`, flags, '👪🏻!');
    }

    for (const [property, suffix] of [
        ['Emoji_Keycap_Sequence', '1️⃣'],
        ['RGI_Emoji_Flag_Sequence', '🇯🇵'],
        ['RGI_Emoji_Modifier_Sequence', '👍🏻'],
        ['RGI_Emoji_Tag_Sequence', String.fromCodePoint(0x1f3f4, 0xe0067, 0xe0062, 0xe0065, 0xe006e, 0xe0067, 0xe007f)],
    ]) {
        for (const prefix of ['0', '2', 'A', 'z', '🦀', '\ue000']) {
            const atom = R`[\p{${property}}\q{${prefix}${suffix}}]`;
            capture(`^.*(?<=(?<choice>${atom}))!$`, 'dv', prefix + suffix + '!');
        }
    }

    for (const source of [
        R`[^\p{Ll}\q{ab|}]`, R`[^\q{ab|}--\p{Ll}]`,
        R`[^[\p{Ll}\q{ab}]&&\q{cd}]`, R`[^[\q{}]&&[\q{cd}\p{Ll}]]`,
        R`[\p{Ll}\q{ab}&&a]`, R`[\p{Ll}&&\q{ab}--a]`, R`[\p{Ll}&&&\q{ab}]`,
        R`[\q{ab}&&\p{Ll}&&]`, R`[\q{ab}--\p{Ll}--]`, R`[\q{a}&&[\p{Ll}--a-z]]`,
        R`[\p{Ll}-\q{a|}]`, R`[\q{a|}-a\p{Ll}]`, R`[\p{unknown}\q{a|}]`, R`[\P{RGI_Emoji}\q{a|}]`,
        R`[\p{Ll}\q{\01|}]`, R`[\p{Ll}\q{\u{}|}]`, R`[\p{Ll}\q{a||!!}]`, R`[\p{Ll}\q{a/|}]`,
        R`[^\p{RGI_Emoji}\q{a}]`, R`[^\p{RGI_Emoji}&&\q{ab}]`, R`[^\p{RGI_Emoji}--\p{Any}]`,
        R`[\p{RGI_Emoji}&&\q{a}--\p{ASCII}]`, R`[\p{RGI_Emoji}&&&\q{a}]`,
        R`[\p{RGI_Emoji}--\q{a}--]`, R`[\p{RGI_Emoji}\q{a}&&\p{Any}]`,
        R`[\p{RGI_Emoji}-\q{a}]`, R`[\p{Basic_Emoji}\q{a||!!}]`, R`[\p{Basic_Emoji}\q{a/|}]`,
    ]) capture(source, 'div', 'A');
} finally {
    rmSync(root, {recursive: true, force: true});
}
