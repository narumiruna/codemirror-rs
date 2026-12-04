// Run with Node 22.14+ and local pinned archives only:
// node crates/parity-tests/tests/fixtures/markdown_unit_markup.mjs /tmp/java-assigned-pins.10yGCH > crates/parity-tests/tests/fixtures/markdown_unit_markup.jsonl
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local npm archives');
const scratch = mkdtempSync(join(tmpdir(), 'markdown-unit-markup-'));
try {
    const {pins, installed, load} = pinnedModules(resolve(process.argv[2]), scratch, {offline: true});
    const {commonmarkLanguage, deleteMarkupBackward, insertNewlineContinueMarkup,
        insertNewlineContinueMarkupCommand, markdown} = await load('@codemirror/lang-markdown');
    const {defaultKeymap} = await load('@codemirror/commands');
    const {keymap, runScopeHandlers} = await load('@codemirror/view');
    const {EditorSelection, EditorState, StateEffect, Text, Transaction} = await load('@codemirror/state');
    const {indentUnit, syntaxTree} = await load('@codemirror/language');
    const emit = row => console.log(JSON.stringify(row));
    emit({packages: [...installed.keys()].sort().map(key => {
        const {name, version, integrity} = pins.get(key);
        return {name, version, integrity};
    })});

    const units = s => Array.from({length: s.length}, (_, i) => s.charCodeAt(i));
    const lines = doc => doc.toJSON().map(units);
    const selection = ({ranges, mainIndex}) => ({ranges: ranges.map(r => [r.anchor, r.head,
        r.assoc, r.bidiLevel, r.goalColumn ?? null, r.undirectional]), main: mainIndex});
    const effectType = StateEffect.define();
    function snapshot(tr) {
        const changes = [];
        tr.changes.iterChanges((from, to, newFrom, newTo, insert) => {
            changes.push([from, to, newFrom, newTo, lines(insert)]);
        }, true);
        return {changes, lines: lines(tr.newDoc), selection: selection(tr.newSelection),
            event: tr.annotation(Transaction.userEvent), scroll: tr.scrollIntoView,
            effects: tr.effects.filter(e => e.is(effectType)).map(e => e.value)};
    }

    function capture(name, command, marked, opts = {}) {
        const clean = [], ranges = [];
        let from = 0;
        for (const line of marked) {
            let text = '';
            // Index by code unit, including any surrogate halves and literal CR/LF.
            for (let i = 0; i < line.length; i++) {
                if (line[i] !== '|') text += line[i];
                else {
                    const at = from + text.length;
                    ranges.push(opts.nonempty ? EditorSelection.range(at, at - 1) :
                        EditorSelection.cursor(at, opts.metadata ? 1 : 0,
                            opts.metadata ? 2 : undefined, opts.metadata ? 17 : undefined));
                }
            }
            clean.push(text);
            from += text.length + 1;
        }
        assert(ranges.length, name);
        const proposed = [];
        const extensions = [EditorState.allowMultipleSelections.of(true)];
        // The commands share commonmarkLanguage's data facet. No mounts,
        // EditorView, keymap, or document code execution is needed.
        if (!opts.inactive) extensions.push(commonmarkLanguage);
        if (opts.separator != null) extensions.push(EditorState.lineSeparator.of(opts.separator));
        if (opts.indent != null) extensions.push(indentUnit.of(opts.indent), EditorState.tabSize.of(8));
        if (opts.readOnly) extensions.push(EditorState.readOnly.of(true));
        if (opts.filter) extensions.push(EditorState.transactionFilter.of(tr => {
            proposed.push(snapshot(tr));
            assert(tr.isUserEvent('input') && tr.scrollIntoView);
            return [tr, {selection: EditorSelection.cursor(0), effects: effectType.of(tr.newDoc.lines), sequential: true}];
        }));
        const state = EditorState.create({doc: Text.of(clean), extensions,
            selection: EditorSelection.create(ranges, opts.main ?? ranges.length - 1)});
        const run = command === 'delete' ? deleteMarkupBackward : command === 'tight' ?
            insertNewlineContinueMarkupCommand({nonTightLists: false}) : insertNewlineContinueMarkup;
        let tr = null;
        const handled = run({state, dispatch(value) { assert.equal(tr, null); tr = value; }});
        assert.equal(handled, tr != null, name);
        if (tr) assert.deepEqual(lines(tr.state.doc), lines(tr.newDoc));
        if (opts.pair) {
            const after = opts.pair === 'after';
            const doc = (after ? tr.newDoc : state.doc).toJSON().join('\n');
            const ranges = (after ? tr.newSelection : state.selection).ranges;
            assert(ranges.some(({head}) => /[\ud800-\udbff][\udc00-\udfff]/.test(doc.slice(head - 1, head + 1))), name);
        }
        assert(proposed.length <= 1);
        let listSyntax;
        if (opts.listSyntax) {
            listSyntax = [];
            syntaxTree(state).iterate({enter({name, from, to}) {
                if (['OrderedList', 'ListItem', 'ListMark', 'Paragraph', 'Emphasis',
                    'FencedCode', 'SetextHeading2'].includes(name))
                    listSyntax.push([name, from, to]);
            }});
        }
        let keyResult;
        if (opts.key) {
            const keyState = EditorState.create({doc: state.doc, selection: state.selection,
                extensions: [keymap.of(defaultKeymap), markdown({addKeymap: !opts.disableKeys})]});
            let keyTr = null;
            const view = {state: keyState, dispatch(value) { keyTr = value; }};
            const key = runScopeHandlers(view, {key: opts.key}, 'editor');
            assert.equal(key, keyTr !== null);
            keyResult = keyTr && snapshot(keyTr);
        }
        emit({name, command, opts, lines: lines(state.doc), selection: selection(state.selection),
            proposed: proposed[0] ?? null, result: tr && snapshot(tr), listSyntax, keyResult});
    }

    capture('bullet and astral content', 'enter', ['- 😀|cat'], {key: 'Enter'});
    capture('fall back to the editor key outside markup', 'enter', ['*😀*|'], {key: 'Enter'});
    capture('disabled markup key falls through to the editor', 'enter', ['- 😀|cat'], {key: 'Enter', disableKeys: true});
    capture('Backspace removes list markup before the editor key', 'delete', ['- |😀'], {key: 'Backspace'});
    capture('checked task spelling in plain CommonMark list', 'enter', ['- [X] 😀|']);
    capture('quoted list with a tab before its marker', 'enter', ['>\t- 😀|']);
    capture('ordered renumbering stops at a gap', 'enter', ['8. 一😀|', '009. \ud800', '10. é', '13. end']);
    capture('nested ordered list', 'enter', ['1. outer', '   1) café|', '   2) \udc00', '2. tail']);
    capture('empty nested item exits and advances outer list', 'tight', ['8. a', '   1. x', '   2. |', '9. outer next']);
    capture('non-1 nested marker interrupts the outer paragraph', 'enter',
        ['1. outer', '   8) café|', '   9) \udc00', '2. tail'], {listSyntax: true});
    capture('empty item exits a same-delimiter nested list started by non-1', 'tight',
        ['8. a', '   9. x', '   10. |', '9. outer next'], {listSyntax: true});
    capture('non-1 starts no list outside ordered-list context', 'enter',
        ['outer', '8) prose|'], {listSyntax: true});
    capture('a containing bullet list alone does not permit non-1', 'enter',
        ['- outer', '  8. prose|'], {listSyntax: true});
    capture('blank 1 marker cannot interrupt outside an ordered list', 'enter',
        ['outer', '1. |'], {listSyntax: true});
    capture('blank marker can start a nested ordered list', 'tight',
        ['1. outer', '   7. |', '   8. next', '2. tail'], {listSyntax: true});
    capture('blank 1 marker can also interrupt inside an ordered list', 'tight',
        ['> 1. a', '>    1.|', '>    2. next'], {listSyntax: true});
    capture('nested lists with differing sibling delimiters stay separate', 'enter',
        ['1. outer', '   7. a', '   8) b|', '   9) next', '2. tail'], {listSyntax: true});
    capture('ordered ancestor through a quote and bullet list', 'enter',
        ['1. > - a', '   >   077) *cats*|', '   >   078) next'], {listSyntax: true});
    capture('multi-digit interrupt preserves stored CRLF and surrogate offsets', 'enter',
        ['> 1. \ud800😀', '>    010. *😀*\r\n|\udc00', '>    011. next'],
        {listSyntax: true, separator: '\r\n'});
    capture('four extra spaces do not interrupt an ordered item paragraph', 'enter',
        ['1. outer', '       7. prose|', '2. tail'], {listSyntax: true});
    capture('ten-digit start does not interrupt an ordered item paragraph', 'enter',
        ['1. outer', '   1234567890) prose|', '2. tail'], {listSyntax: true});
    capture('nested interrupt keeps the Setext heading in its own item', 'enter',
        ['1. outer', '   7. title|', '      ---', '2. tail'], {listSyntax: true});
    capture('marker-like text in the new nested fence is not a list item', 'enter',
        ['1. outer', '   7. ```', '      8. 😀|', '      ```', '2. tail'], {listSyntax: true});
    capture('empty first list item exits', 'enter', ['1. |', '2. 猫']);
    capture('empty second item loosens tight list', 'enter', ['1. α😀', '2. |', '3. tail']);
    capture('tight option exits and renumbers', 'tight', ['1. α😀', '2. |', '3. tail']);
    capture('tight option keeps loose list continuation', 'tight', ['- α', '', '- \ud800|']);
    capture('already loose list in a quote', 'enter', ['> - α', '>', '> - \udc00|']);
    capture('two aligned empty quotes preserve caret metadata', 'enter', ['  > alpha', '  > ', '  > |'], {metadata: true});
    capture('single blank quote continues', 'enter', ['> 😀', '> |']);
    capture('quote without trailing space', 'enter', ['>|']);
    capture('space after opening quote with literal CR', 'enter', ['> \r|\udc00']);
    capture('extra indent inside quoted list', 'enter', ['>   - 😀|']);
    capture('quoted literal LF before a list marker', 'enter', ['>\n- 😀|']);
    capture('quoted raw CR before a list marker', 'enter', ['>\r- 😀|']);
    capture('inline HTML within unmounted quote', 'enter', ['> <i title="x|">😀</i>']);
    capture('unmounted HTML block within a quote', 'enter', ['> <div>', '> 😀|', '> </div>']);
    capture('unmounted fenced code declines', 'enter', ['> ```txt', '> \ud800|', '> ```']);
    capture('indented code in a list', 'enter', ['- a', '', '      code😀|']);
    capture('literal CRLF and private use survive insertion', 'enter', ['- \ue000\r\n\ud800|\udc01\r'], {pair: 'before'});
    capture('literal CRLF on both sides survive insertion', 'enter', ['- \ud800\r\n😀|\r\n\udc00', '']);
    capture('trailing literal CR LF are trimmed as whitespace', 'enter', ['- 😀\r\n|']);
    capture('leading literal LF continues lazy list indentation', 'enter', ['- 😀', '\n tail\ud800|']);
    capture('U+0085 is not whitespace', 'enter', ['- 😀\u0085|']);
    capture('U+FEFF and NBSP are whitespace', 'enter', ['- 😀\ufeff\u00a0|']);
    capture('lazy nested indent with tabs and NBSP', 'enter', ['- outer', '  - 猫', '\u00a0\t\u00a0\u00a0tail|']);
    capture('dedented lazy line with astral character', 'enter', ['- 猫', ' 😀|']);
    capture('tab indentation normalization ignores configured tab width', 'enter', ['123. outer', '     - 😀|'], {indent: '\t'});
    capture('CRLF output separator uses a single stored break', 'enter', ['- 😀|\r\n\ud800', '- tail'], {separator: '\r\n'});
    capture('wide separator in a loose list affects the caret', 'enter', ['- α', '', '- 😀|sentinel'], {separator: '::'});
    capture('keep a resulting caret inside a pair', 'enter', ['- α', '', '- \ud800|😀a'], {separator: '::', pair: 'after'});
    capture('custom separator collision only interprets generated markup', 'enter', ['- 😀|sentinel-'], {separator: '-'});
    capture('explicit empty separator uses default command break', 'enter', ['- 😀|'], {separator: ''});
    capture('multi-caret with non-last main and interacting renumber edits', 'enter', ['1. α|😀|', '2. β|', '3. \ud800'], {main: 1});
    capture('multi-caret with one no-op is all or nothing', 'enter', ['- 😀|', '', 'plain|']);
    capture('multi-caret accepts a pair-interior position after a lone unit', 'enter', ['- \ud800|', '- \ud83d|\ude00'], {pair: 'before'});
    capture('nonempty backward selection declines', 'enter', ['- 😀x|'], {nonempty: true});
    capture('caret before first marker declines', 'enter', ['|- 😀']);
    capture('inactive language declines', 'enter', ['- 😀|'], {inactive: true});
    capture('read-only Enter is guarded by the Rust host', 'enter', ['- 😀|'], {readOnly: true});
    capture('typed transaction filter sees exact proposal before applying', 'enter', ['- 😀|', '- \ud800\r\nX|'], {filter: true, main: 0});
    capture('no-op never calls the filter', 'enter', ['plain|'], {filter: true});

    capture('backspace deletes first list marker', 'delete', ['- |😀\r\n\ud800']);
    capture('backspace blanks later ordered marker', 'delete', ['9. α', '10. |😀']);
    capture('backspace blanks a later indented list marker with tabs', 'delete', ['10. α', '11. |😀'], {indent: '\t'});
    capture('backspace removes excess marker padding', 'delete', ['-   |\ud800']);
    capture('backspace at a task marker in plain CommonMark list', 'delete', ['- [x] |😀']);
    capture('backspace deletes literal whitespace after a list marker', 'delete', ['- \r\n|\udc00']);
    capture('backspace removes unmounted quote', 'delete', ['> |😀']);
    capture('backspace removes one nested marker', 'delete', ['> > |😀']);
    capture('backspace follows list through blank quoted line', 'delete', ['> - α', '>    |']);
    capture('backspace immediately after list marker in quote with extra indent', 'delete', ['>   - |😀']);
    capture('backspace inside unmounted inline HTML', 'delete', ['> <i|>😀']);
    capture('backspace in fence declines', 'delete', ['> ~~~txt', '> |😀', '> ~~~']);
    capture('backspace no-op after prose', 'delete', ['- 😀|']);
    capture('backspace read-only policy', 'delete', ['- |😀'], {readOnly: true});
    capture('backspace multiple markers retains main', 'delete', ['- |😀', '-    |\udc00'], {main: 0});
    capture('backspace rejects both when second caret cannot delete markup', 'delete', ['- |😀', '- \ud800|']);
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
