// Run from the repository root with a failing curl stub first on PATH:
// node crates/parity-tests/tests/fixtures/search_utf16_regexp.mjs <archive-root> | diff - crates/parity-tests/tests/fixtures/search_utf16_regexp.jsonl
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

const scratch = mkdtempSync(join(tmpdir(), 'search-utf16-regexp-'));
try {
    const modules = pinnedModules(resolve(process.argv[2]), scratch);
    const {Text} = await modules.load('@codemirror/state');
    const {RegExpCursor} = await modules.load('@codemirror/search');
    assert.equal(modules.pins.get('@codemirror/search').version, '6.7.3');
    assert.equal(modules.pins.get('@codemirror/state').version, '6.7.6');
    const units = s => Array.from({length: s.length}, (_, i) => s.charCodeAt(i));
    const high = '\ud83d', low = '\ude00', pair = high + low;
    const stored = ['A\nB\r', 'C\rD'];

    for (const {name, lines, pattern, from = 0, to, ignoreCase = false, pad = 0} of [
        {name: 'lone high, lone low and paired units in captures', lines: [high + 'x' + low + pair + high], pattern: '(\\p{Surrogate})|(' + pair + ')'},
        {name: 'raw low-surrogate pattern finds a low only when scanning to it', lines: ['x' + low + pair + 'x' + low], pattern: '(' + low + ')'},
        {name: 'raw high-surrogate pattern does not match a pair', lines: [high + pair + high], pattern: '(' + high + ')'},
        {name: 'adjacent Unicode escapes that are not a pair', lines: [high + 'a'], pattern: '(\\uD83D\\u0061)'},
        {name: 'escaped Unicode pair is one quantified atom', lines: [pair + pair + high], pattern: '(\\uD83D\\uDE00{2})'},
        {name: 'braced escapes do not combine into a pair', lines: [pair + high], pattern: '(\\u{D83D}\\u{DE00})'},
        {name: 'end cut exposes the high half to a Unicode atom', lines: ['A' + pair + 'B'], pattern: '(\\p{Surrogate})$', from: 1, to: 2},
        {name: 'linewise start on clipped low advances to following content', lines: ['A' + pair + 'B'], pattern: '(.)', from: 2},
        {name: 'linewise start on low skips consecutive lone lows as well', lines: ['A' + pair + low + 'B'], pattern: '(.)', from: 2},
        {name: 'linewise lookbehind retains the prefix and the full pair', lines: ['A' + pair + 'B'], pattern: '(?<=(.))(B)', from: 2},
        {name: 'multiline lookbehind retains only the clipped low in its prefix', lines: ['A' + pair + 'B'], pattern: '(?<=(\\p{Surrogate}))([\\s\\S])', from: 2},
        {name: 'multiline right cut preserves lone high in capture', lines: ['A' + pair + 'B'], pattern: '([\\s\\S])$', from: 1, to: 2},
        {name: 'low at stored line start is found after linewise miss', lines: ['A', low + 'B'], pattern: '(\\p{Surrogate})'},
        {name: 'low at initial stored line start is skipped', lines: ['A', low + 'B'], pattern: '(\\p{Surrogate})', from: 2},
        {name: 'linewise anchors see content CR and LF as regex terminators', lines: stored, pattern: '^(.)$'},
        {name: 'hex LF is linewise and matches only content LF', lines: stored, pattern: '(\\x0A)'},
        {name: 'LF escape sees content LF and stored breaks', lines: stored, pattern: '(\\n)'},
        {name: 'content CR and stored break have separate captures', lines: ['A\r', 'B\r\nC'], pattern: '(\\r)(\\n)'},
        {name: 'stored break prevents surrogate pairing across lines', lines: [high, low], pattern: '(\\p{Surrogate})(\\n)(\\p{Surrogate})'},
        {name: 'linewise empty cursor does not round to a preceding unit', lines: [pair + low, '', 'x'], pattern: '()'},
        {name: 'linewise empty immediately after nonempty match is suppressed', lines: ['a', '', 'b'], pattern: '(a)|()'},
        {name: 'multiline zero-width retry moves one unit before Unicode exec', lines: [pair, 'a'], pattern: '()|(\\n)'},
        {name: 'linewise empty window can match at its end', lines: ['ab'], pattern: '($)', from: 1, to: 1},
        {name: 'multiline empty window skips the direct empty hit', lines: ['ab'], pattern: '($)|(\\n)', from: 1, to: 1},
        {name: 'Unicode ignore-case word characters with an optional capture', lines: ['Kſ ' + high + 'X'], pattern: '(\\w{2})(x)?', ignoreCase: true},
        {name: 'named captures keep numbered slots and unset values', lines: [pair + high + '!'], pattern: '(?<lone>\\p{Surrogate})|(?<other>.)'},
        {name: 'a literal backslash followed by B is not a non-word boundary', lines: ['\\B'], pattern: '(\\\\B)'},
        {name: 'V8 non-word boundary can be inside a full pair', lines: ['x' + pair + 'a'], pattern: '(\\B)'},
        {name: 'Unicode backreference cannot copy only the high half of a pair', lines: [high + pair], pattern: '(\\p{Surrogate}|.)\\1'},
        {name: 'a failed partial-pair copy can backtrack to another alternative', lines: [high + pair], pattern: '(\\p{Surrogate})\\1|(.)'},
        {name: 'numbered backreferences copy both lone surrogates and complete pairs', lines: [high + high + pair + pair], pattern: '(\\p{Surrogate}|.)\\1'},
        {name: 'a right cut exposes a high surrogate to a backreference', lines: [high + pair], pattern: '(\\uD83D)\\1', to: 2},
        {name: 'backward copy cannot take a trailing unit from a complete pair', lines: [pair + pair + 'X ' + pair + low + 'X ' + low + low + 'X'], pattern: '(?<=\\1(\\p{Surrogate}|.))X'},
        {name: 'a named case-folded copy preserves the captured spelling and width', lines: ['Kk ſS 𐐀𐐨'], pattern: '(?<letter>.)\\k<letter>', ignoreCase: true},
        {name: 'a reference can copy an earlier closed slot into another capture', lines: ['ab aa bb ba'], pattern: '(a)(\\1)'},
        {name: 'forward and unset references consume no units', lines: ['ac bbc'], pattern: '\\2(a|(b))\\2c'},
        {name: 'a duplicate name copies only the active slot', lines: ['ab aa bb ba'], pattern: '(?:(?<n>a)|(?<n>b))\\k<n>'},
        {name: 'the reference site controls case folding', lines: ['KK kK kk KK Kk'], pattern: '(?i:(k))(?-i:\\1)'},
        {name: 'a quantifier repeats the whole guarded reference', lines: [pair.repeat(4)], pattern: '(.)\\1{2}'},
        {name: 'a reference copies a stored break between multiline captures', lines: ['a', '', 'b'], pattern: '(\\n)\\1'},
        {name: 'a consuming backreference pattern can use a non-word boundary', lines: ['x' + pair + 'aa aaa'], pattern: '\\B(a)\\1'},
        {name: 'a failed empty copy inside a pair leaves its capture unset', lines: ['x' + pair + 'a'], pattern: '(\\B)\\1|(\\B)'},
        {name: 'an unset capture cannot be copied inside a pair', lines: ['x' + pair + 'a'], pattern: '(\\B)(a)?\\2|(\\B)'},
        {name: 'a forward copy also fails inside a pair', lines: ['x' + pair + 'a'], pattern: '(\\B)\\2(a)?|(\\B)'},
        {name: 'an optional copy can be skipped inside a pair', lines: ['x' + pair + 'a'], pattern: '(\\B)(\\1)?'},
        {name: 'a failed copy makes a negative lookahead succeed', lines: ['x' + pair + 'a'], pattern: '(\\B)(?!\\1)'},
        {name: 'a backward copy of an empty capture fails inside a pair', lines: ['x' + pair + 'a'], pattern: '(?<=\\1(\\B))|(\\B)'},
        {name: 'a named copy fails inside a pair but still works elsewhere', lines: ['x' + pair + 'a Aa x' + pair + 'a'], pattern: '(?<n>\\B|a)\\k<n>|(\\B)', ignoreCase: true},
        {name: 'a duplicate name fails inside a pair but copies the active slot elsewhere', lines: ['x' + pair + 'a aa x' + pair + 'a'], pattern: '(?:(?<n>\\B)|(?<n>a))\\k<n>|(\\B)'},
        {name: 'anchors still fail when a backreference fallback matches inside a pair', lines: ['x' + pair + 'a'], pattern: '(\\B)\\1|(\\B)(?:^|$)|(\\B)'},
        {name: 'a multiline window can report a pair interior before a stored break', lines: ['x' + pair + 'a', 'z'], pattern: '(\\B)\\1|(\\B)|(\\n)'},
        {name: 'a match at the lead unit takes precedence over an interior fallback', lines: ['x' + pair + 'a'], pattern: '(\\B)\\1|(\\B)|(.)'},
        {name: 'multiline chunk is observable before a negative lookahead can see a stored break', lines: ['Qaaaaaaaaaaa', 'B'], pattern: '(Q)(?!a{11}\\n)', pad: 4988},
        {name: 'multiline near-edge match retries in the grown chunk', lines: ['Qaaaaaa', 'B'], pattern: '(Q)(?!a{6}\\n)', pad: 4993},
        {name: 'multiline miss grows the chunk to find a spanning match', lines: ['Qaaaaaa', 'B'], pattern: '(Q)(a{6})(\\n)(B)', pad: 4993},
        {name: 'multiline window can return a match past the requested end', lines: ['Q'], pattern: '(Q)|(\\n)', pad: 5001, to: 5001},
        {name: 'multiline miss shrinks the oversized window and retries its anchor', lines: ['QB'], pattern: '(Q)$|(\\n)', pad: 5000, to: 5001},
        {name: 'multiline miss in both oversized and shrunk windows terminates', lines: ['QB'], pattern: '(Z)$|(\\n)', pad: 5000, to: 5001},
        {name: 'an open ancestor is empty but its later closed copy consumes text', lines: [pair + ' aa a'], pattern: String.raw`((\1a))\1`},
        {name: 'a named self-reference is empty but its later copy keeps exact units', lines: [pair + pair + ' ' + high + high], pattern: String.raw`(?<\u006e>.\k<n>)\k<n>`},
        {name: 'an open self-reference still succeeds inside a pair', lines: ['x' + pair + 'a'], pattern: String.raw`(\B\1)|(\B)`},
        {name: 'an open reference stays empty when repeated in lookbehind', lines: [pair + 'aX aaX'], pattern: String.raw`(?<=(a\1{2}))X`},
        {name: 'an open duplicate name is empty even inside a pair', lines: ['x' + pair + 'b'], pattern: String.raw`(?:(?<n>b)|(?<n>\B\k<n>))`},
    ]) {
        const doc = Text.of(lines.map((line, i) => i === 0 ? 'x'.repeat(pad) + line : line));
        const end = to ?? doc.length;
        const matches = [];
        for (const hit of new RegExpCursor(doc, pattern, {ignoreCase}, from, end)) {
            assert.ok(hit.precise, name);
            assert.ok(matches.length <= doc.length + 1, name);
            matches.push([hit.from, hit.to, Array.from(hit.match, part => part === undefined ? null : units(part))]);
        }
        console.log(JSON.stringify({name, lines: lines.map(units), pattern: units(pattern), range: [from, end], ignoreCase, pad, matches}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
