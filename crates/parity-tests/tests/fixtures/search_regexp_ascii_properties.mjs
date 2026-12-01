// Capture with capture_browser_fixture.mjs and pinned @codemirror/search.
import {RegExpCursor, SearchQuery, replaceAll, search, setSearchQuery} from '@codemirror/search';
import {EditorState, Text, Transaction} from '@codemirror/state';

const R = String.raw;
const cases = [
    ['lookahead retains the first ASCII capture', R`(?=(\p{ASCII}))`, false, '🦀Aéz'],
    ['lookbehind uses a bracketed hex property', R`(?<=([\p{ASCII_Hex_Digit}]))_`, false, '🦀A_éz_z_', '[$1]'],
    ['ASCII includes Kelvin sign and long s under ignore-case', R`(?=(\p{ASCII}))(.)`, true, '🦀ſKéZ'],
    ['negated ASCII folds the complement under ignore-case', R`(?=([\P{ASCII}]))(.)`, true, '🦀ſKsSkKéZ'],
    ['final iteration clears a capture from a hex property', R`(?:([\p{AHex}])|_){2}`, false, '🦀A_/_f/é9/', '<$1>'],
    ['unbounded ASCII stays linear', R`(\p{ASCII})+`, false, '🦀Aéz'],
    ['unbounded hex property stays linear', R`(\p{AHex})+`, false, '🦀A_/_f/é9/'],
    ['positive class composes with explicit non-ASCII atoms', R`(?=([\p{ASCII}🦀]))`, false, '🦀Aéz'],
    ['non-class negation keeps case-equivalent ASCII atoms', R`(?=(\P{ASCII}))(.)`, true, 'ŋſKsSkKéZ'],
    ['outer negation inverts the folded class', R`(?=[^\P{ASCII}])(.)`, true, '🦀ſKsSkKéZ'],
    ['bounded matching observes the local case flag', R`(?i:(?=(\p{ASCII})))(.)`, false, '🦀ſKéAZ'],
    ['hex complement respects a local case opt-out', R`(?-i:(?=(\P{AHex})))(.)`, true, '🦀ſKéAZf_'],
    ['mixed literal range and hex aliases', R`(?<=([u-w\p{AHex}\p{ASCII_Hex_Digit}]))_`, false, '🦀v_A_z_é_f_'],
    ['captures keep offsets after an optional matched property', R`(?<=([\p{ASCII}])([\p{AHex}])?)_`, false, '🦀A_9f_é_z_'],
    ['linear properties besides the bounded set remain available', R`(\p{Script=Greek})+`, false, 'é_αβ_9'],
];
const encoder = new TextEncoder();
globalThis.nativeSupport = cases.map(([name, pattern, ignoreCase, source, replacement]) => {
    const byteAt = at => {
        const unit = source.charCodeAt(at);
        if (unit >= 0xdc00 && unit <= 0xdfff) throw new Error('Cannot map a split surrogate to UTF-8');
        return encoder.encode(source.slice(0, at)).length;
    };
    const matches = [...new RegExpCursor(Text.of([source]), pattern, {ignoreCase})]
        .map(({from, to, match}) => [byteAt(from), byteAt(to), Array.from(match, value => value ?? null)]);
    let replaced;
    if (replacement != null) {
        const editor = EditorState.create({doc: source, extensions: search()});
        const query = new SearchQuery({search: pattern, regexp: true, caseSensitive: !ignoreCase, replace: replacement});
        const state = editor.update({effects: setSearchQuery.of(query)}).state;
        const handled = replaceAll({state, dispatch(spec) {
            const transaction = state.update(spec), changes = [];
            transaction.changes.iterChanges((from, to, _newFrom, _newTo, insert) => {
                changes.push([byteAt(from), byteAt(to), insert.toString()]);
            });
            replaced = {changes, text: transaction.newDoc.toString(), event: transaction.annotation(Transaction.userEvent)};
        }});
        if (!handled || replaced == null) throw new Error(`Replacement did not run: ${name}`);
    }
    return JSON.stringify({name, pattern, ignoreCase, source, matches, replacement, replaced});
});
