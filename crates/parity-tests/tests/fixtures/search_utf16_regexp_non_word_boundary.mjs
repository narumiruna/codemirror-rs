// node crates/parity-tests/tests/fixtures/search_utf16_regexp_non_word_boundary.mjs <archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

const scratch = mkdtempSync(join(tmpdir(), 'search-unit-non-word-boundary-'));
try {
    const {load, pins} = pinnedModules(resolve(process.argv[2]), scratch);
    const {Text, EditorState} = await load('@codemirror/state');
    const {RegExpCursor, replaceAll, search, SearchQuery, setSearchQuery} = await load('@codemirror/search');
    assert.equal(pins.get('@codemirror/search').version, '6.7.3');
    assert.equal(pins.get('@codemirror/state').version, '6.7.6');
    const units = s => Array.from({length: s.length}, (_, i) => s.charCodeAt(i));
    const raw = String.raw;
    const pair = '😀', high = '\ud83d', low = '\ude00';
    // A position inside a pair has no line edge and no consumable code point
    // in either direction. Only the zero-width paths can match there.
    const interior = raw`(\B)(?!([\s\S]))(?<!([\s\S]))`;
    for (const {name, lines, pattern, from = 0, to, ignoreCase = false, pad = 0, replacement} of [
        {name: 'empty matches between word units and between non-word units', lines: ['ab ! ', '', 'Q'], pattern: raw`(\B)`},
        {name: 'multiple interiors precede later ordinary hits', lines: ['x😀a𐐀b😀K zz'], pattern: raw`(\B)`},
        {name: 'word and non-word boundaries remain distinct under Unicode ignore-case', lines: ['Kſ😀ſK K!ſ'], pattern: raw`(\B)|(\b)`, ignoreCase: true},
        {name: 'scoped case flags can select different alternatives at a pair lead', lines: ['K😀ſ Kſ'], pattern: raw`(?-i:(\B))|(?i:(\B))`, ignoreCase: true},
        {name: 'an ordinary match at the lead wins over the pair interior', lines: ['!😀! x😀b'], pattern: raw`(\B)(?:(.)|())`},
        {name: 'a non-word boundary followed by a consuming atom cannot split a pair', lines: ['x😀a y😀!b ab'], pattern: raw`(\B)(.)`},
        {name: 'positive lookbehind never captures the lead alone at the interior', lines: ['x😀a xx'], pattern: raw`(?<=(.))(\B)`},
        {name: 'positive lookahead never captures the trail alone at the interior', lines: ['x😀a xx'], pattern: raw`(\B)(?=(.))`},
        {name: 'a counted group preserves empty and unset capture slots', lines: ['x😀a'], pattern: raw`(?:(\B)(?=(a)?)()){2}`},
        {name: 'lookaround exposes only empty capture slots inside a pair', lines: ['x😀a'], pattern: raw`(?<=())(?=(?<point>\B))(?!(.))(?<!([a^$]))`},
        {name: 'a pair interior is not a line anchor even inside a negation', lines: ['x😀a'], pattern: raw`(?!^)(?<!$)(\B)`},
        {name: 'anchor alternatives cannot create a match inside a pair', lines: ['x😀a', ''], pattern: raw`(^\B)|(\B$)`},
        {name: 'a dollar in a capture name or character class is not an anchor', lines: ['x😀a', '$^', 'é😀b'], pattern: raw`(?<$>\B)(?!(.))(?<!([a^$]))|(^[$^])|é$`},
        {name: 'escaped backslash before B is not an assertion', lines: ['x😀a\\B'], pattern: raw`(\\B)`},
        {name: 'a linewise right cut exposes only a lone high to consuming paths', lines: ['x😀a'], pattern: raw`(\B)|(\p{Surrogate})`, to: 2},
        {name: 'a linewise start inside a pair advances beyond the low units', lines: ['x' + pair + low + '!xx'], pattern: raw`(\B)|(!)`, from: 2},
        {name: 'lone units do not create a false pair-interior match', lines: [high + 'x' + low + 'a' + pair + 'X'], pattern: interior},
        {name: 'a stored break never joins high and low into a pair', lines: [high, low + 'b'], pattern: interior},
        {name: 'multiline scans into the first pair after clipping its prefix', lines: ['!' + pair + 'x', 'z'], pattern: interior, from: 1},
        {name: 'multiline empty retry rewinds and prefers the ordinary match at a lead', lines: ['!' + pair + 'x', 'z'], pattern: raw`(\B)|(\n)`, from: 1},
        {name: 'multiline execution starting on a clipped low sees no full pair', lines: ['x😀a', 'z'], pattern: interior, from: 2},
        {name: 'a near-edge pair-interior hit survives chunk growth', lines: ['x😀a', 'z'], pattern: interior, pad: 4998},
        {name: 'the oversized multiline window includes a pair beyond the clip', lines: ['x😀a'], pattern: interior, pad: 5000, to: 5001},
        {name: 'Replace All inserts between halves and expands empty and unset captures', lines: ['x😀a𐐀b'], pattern: raw`(?<point>\B)(?!(.))(?<!.)`, replacement: '<$1$2>'},
        {name: 'negative lookahead finds an interior and the line end', lines: ['x😀a'], pattern: raw`(?!(.))()`},
        {name: 'linewise negative lookbehind finds the line start and an interior', lines: ['x😀a'], pattern: raw`(?<!(.))()`},
        {name: 'an ordinary empty match at the lead wins', lines: ['x😀a'], pattern: raw`(?!(a))()`},
        {name: 'a nested negative assertion can expose an interior', lines: ['x😀a'], pattern: raw`(?=(?!.)())(?!$)`},
        {name: 'a positive-only assertion never consumes either half', lines: ['x😀a'], pattern: raw`(?=(.))()`},
        {name: 'a rejected word boundary can expose an interior', lines: ['x😀a'], pattern: raw`(?!\b)()`},
        {name: 'a clipped right edge exposes a lone high to lookahead', lines: ['x😀a'], pattern: raw`(?!(.))()`, to: 2},
        {name: 'a true pair at the growing window edge is not two lone units', lines: ['x😀a', 'z'], pattern: raw`(?<point>)(?!([\s\S]))(?<![\s\S])`, pad: 4998},
        {name: 'Replace All inserts only at paired interiors without B', lines: [high + 'x😀a𐐀b' + low, 'z'], pattern: raw`(?<point>)(?!([\s\S]))(?<![\s\S])`, replacement: '<$1$2>'},
    ]) {
        const doc = Text.of(lines.map((line, i) => i === 0 ? 'x'.repeat(pad) + line : line));
        const end = to ?? doc.length;
        const matches = [];
        for (const hit of new RegExpCursor(doc, pattern, {ignoreCase}, from, end)) {
            assert.ok(hit.precise, name);
            assert.ok(matches.length <= doc.length + 1, name);
            matches.push([hit.from, hit.to, Array.from(hit.match, part => part === undefined ? null : units(part))]);
        }
        let result;
        if (replacement !== undefined) {
            const state = EditorState.create({doc, extensions: [search()]});
            const query = new SearchQuery({search: pattern, replace: replacement, regexp: true, caseSensitive: !ignoreCase});
            assert.ok(query.valid, name);
            const view = {state: state.update({effects: setSearchQuery.of(query)}).state, dispatch(spec) {
                assert.equal(result, undefined, name);
                const tx = this.state.update(spec);
                result = {
                    lines: tx.newDoc.toJSON().map(units),
                    edits: [],
                    takes: [],
                };
                tx.changes.iterChanges((fromA, toA, fromB, toB, inserted) => {
                    result.edits.push([fromA, toA, inserted.toJSON().map(units)]);
                });
                tx.changes.invert(doc).iterChanges((fromA, toA) => result.takes.push([fromA, toA]));
            }};
            assert.equal(replaceAll(view), true, name);
        }
        console.log(JSON.stringify({name, lines: lines.map(units), pattern: units(pattern), range: [from, end], ignoreCase,
            pad, matches, replacement: replacement === undefined ? undefined : units(replacement), result}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
