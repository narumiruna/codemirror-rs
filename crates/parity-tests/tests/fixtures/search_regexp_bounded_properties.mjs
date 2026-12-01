// node search_regexp_bounded_properties.mjs <archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

const R = String.raw;
// Include every whitespace interval and distinguish the properties from \s:
// NEL is not \s, BOM is only \s, and LRM/RLM are only Pattern_White_Space.
const spaces = '🦀\t\x0b\x0c \u0085\u00a0\u1680\u180e\u2000\u200a\u200b\u200e\u200f\u2028\u2029\u202f\u205f\u3000\ufeffX';
const cases = [
    ['White_Space lookahead', R`(?=(\p{White_Space}))`, false, spaces],
    ['space lookbehind in a union', R`(?<=([\p{space}x]))_`, false, '🦀\u0085_\u00a0_\ufeff_x_X_', '[$1]'],
    ['the WSpace alias', R`(?=(\p{WSpace}))`, false, spaces],
    ['Pattern_White_Space with a case-sensitive opt-out', R`(?-i:(?<=([\p{Pattern_White_Space}a]))_)`, true, '🦀a_A_\u200e_\u00a0_\u2029_'],
    ['bracketed Pat_WS complement under local i', R`(?i:(?=([\P{Pat_WS}]))(a|.))`, false, spaces + 'Aa'],
    ['negated class inverts a folded property union', R`(?i:(?=[^\P{White_Space}x])(\p{space}))`, false, spaces],
    ['counted alternatives reset a whitespace capture', R`(?:([\p{White_Space}])|_){2}`, false, '🦀\u0085_/ _/_\u3000/\ufeff_', '<$1>'],
    ['unbounded whitespace alias stays linear', R`(\p{WSpace})+`, false, spaces],
    ['an escaped backslash leaves the alias spelling literal', R`(?=([\\p{WSpace}]))`, false, '🦀WSs\\p{WSpace}'],
    ['bounded anchors keep their Unicode line semantics', R`^(\p{WSpace})x`, false, '🦀\u2028\u00a0x\u2029\ufeffx'],
    ['script properties use the same interval search', R`(?<=([\p{Script=Greek}]))_`, false, '🦀α_é_Δ_'],
    ['u mode folds the lowercase complement only inside i', R`(?i:(?=(\P{Lowercase_Letter}))([a\u00E9k]))_(?-i:(\P{Lowercase_Letter}))`, true, '🦀a_a A_A é_é É_É k_K é_A'],
    ['a property captures LF when the cursor uses a multiline window', R`(?=(\p{White_Space}))\n`, false, '🦀\n A\nB'],
    ['positive surrogate property does not match a whole scalar', R`(?=(\p{gc=Cs}))`, false, '🦀x'],
    ['negative surrogate property consumes a whole scalar', R`(?=(\P{gc=Cs}))(.)`, false, '🦀x'],
];

const root = mkdtempSync(join(tmpdir(), 'search-bounded-properties-'));
try {
    const {load, pins} = pinnedModules(resolve(process.argv[2]), root);
    const {RegExpCursor, SearchQuery, replaceAll, search, setSearchQuery} = await load('@codemirror/search');
    const {EditorState, Text, Transaction} = await load('@codemirror/state');
    for (const name of ['@codemirror/search', '@codemirror/state', '@codemirror/view']) {
        const {version, integrity} = pins.get(name);
        console.log(JSON.stringify({kind: 'pin', name, version, integrity}));
    }
    for (const [name, pattern, ignoreCase, source, replacement] of cases) {
        const byteAt = at => {
            assert.ok(!(source.charCodeAt(at) >= 0xdc00 && source.charCodeAt(at) <= 0xdfff), 'split surrogate');
            return Buffer.byteLength(source.slice(0, at));
        };
        const result = (from, to, match) => [byteAt(from), byteAt(to), Array.from(match, value => value ?? null)];
        const matches = [...new RegExpCursor(Text.of(source.split('\n')), pattern, {ignoreCase})]
            .map(({from, to, match}) => result(from, to, match));
        const runtime = [...source.matchAll(new RegExp(pattern, ignoreCase ? 'gmiu' : 'gmu'))]
            .map(match => result(match.index, match.index + match[0].length, match));
        assert.deepEqual(matches, runtime, name);
        let replaced;
        if (replacement != null) {
            const editor = EditorState.create({doc: source, extensions: search()});
            const query = new SearchQuery({search: pattern, regexp: true, caseSensitive: !ignoreCase, replace: replacement});
            const state = editor.update({effects: setSearchQuery.of(query)}).state;
            assert.ok(replaceAll({state, dispatch(spec) {
                const transaction = state.update(spec), changes = [];
                transaction.changes.iterChanges((from, to, _newFrom, _newTo, insert) => {
                    changes.push([byteAt(from), byteAt(to), insert.toString()]);
                });
                replaced = {changes, text: transaction.newDoc.toString(), event: transaction.annotation(Transaction.userEvent)};
            }}), name);
        }
        console.log(JSON.stringify({name, pattern, ignoreCase, source, matches, replacement, replaced}));
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
