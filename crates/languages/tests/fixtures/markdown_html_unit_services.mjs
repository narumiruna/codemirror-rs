// node markdown_html_unit_services.mjs <offline archive root> > markdown_html_unit_services.jsonl
import assert from 'node:assert/strict';
import {appendFileSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local npm archives');
const scratch = mkdtempSync(join(tmpdir(), 'markdown-html-unit-services.'));
const emit = row => console.log(JSON.stringify(row));
const units = s => s == null ? null : s.split('').map(ch => ch.charCodeAt(0));
function unmark(marked) {
    const positions = [];
    let offset = 0;
    const lines = marked.map(line => {
        let text = '';
        for (const ch of line.split('')) {
            if (ch === '|') positions.push(offset + text.length);
            else text += ch;
        }
        offset += text.length + 1;
        return text;
    });
    return {lines, positions};
}

try {
    const {pins, installed, install, load} = pinnedModules(resolve(process.argv[2]), scratch, {offline: true});
    // Expose the DOM input path on the verified scratch copy of the package.
    appendFileSync(install('@codemirror/view').url, '\nexport {applyDOMChangeInner};\n');
    const {applyDOMChangeInner, EditorView} = await load('@codemirror/view');
    const {CompletionContext} = await load('@codemirror/autocomplete');
    const {html, htmlLanguage, htmlCompletionSource, autoCloseTags} = await load('@codemirror/lang-html');
    const {markdown, commonmarkLanguage} = await load('@codemirror/lang-markdown');
    const {EditorSelection, EditorState, Text, Transaction} = await load('@codemirror/state');
    emit({packages: [...installed.keys()].sort().map(name => {
        const {version, integrity} = pins.get(name);
        return {name, version, integrity};
    })});

    const bundle = markdown(), disabled = markdown({completeHTMLTags: false});
    const make = (lines, extensions) => EditorState.create({doc: Text.of(lines), extensions});
    const get = (state, at, side = -1) => state.languageDataAt('autocomplete', at, side);
    const htmlSource = get(make(['<div>'], bundle), 3)[0];
    const proseSource = get(make(['text'], bundle), 0)[0];
    assert.equal(typeof htmlSource, 'function');
    assert.notEqual(htmlSource, htmlCompletionSource);
    assert.notEqual(htmlSource, get(make(['<div>'], html()), 3)[0]);
    assert.notEqual(htmlSource, proseSource);
    assert.equal(htmlSource, get(make(['<div>'], disabled), 3)[0]);
    assert.equal(htmlSource, get(make(['<div>'], markdown()), 3)[0]);
    assert.equal(proseSource, get(make(['text'], markdown()), 0)[0]);
    const first = () => null, last = () => null;
    const sourceIds = new Map([[htmlSource, 'html'], [proseSource, 'prose'], [first, 'first'], [last, 'last']]);
    const samples = ['', 'a', '/a', '<a', '</a', 'a b', 'a>', 'a=', '"', "'", '\u00b7', '\u00a0', '\uFEFF', '\u0085', '\uD800', '\uDC00', '😀', 'a\n'];
    const separator = '~~';
    const catalogs = new Map();
    const queries = [];
    for (const [name, marked, mode = 'stock'] of [
        ['prose and unfinished inline tags', ['😀\uD800 prose <sp|', '', 'plain| text']],
        ['inline mount start, attributes and end', ['😀 text |<a hr|ef="/">|label|</a>| after']],
        ['block mount start, text and end', ['|<div>|😀\uDC00|</div>|', '', 'tail']],
        ['parent children and close boost', ['<select>', '  <|op|', '</select>']],
        ['explicit markup in an unfinished element', ['<div><select>😀|', 'text|']],
        ['unquoted value and following delimiter', ['<input type=te|xt>']],
        ['quoted values preserve the existing quote', ["<div dir='rt|l|' title=\"x|y\">"]],
        ['global and local attributes', ['<input dis|abled>']],
        ['unknown value has no validity', ['<div data-x=hi|']],
        ['closers keep original units and check lookahead', ['<div><名\uD83D|\uDE00-\uD800></| >']],
        ['different ancestor names get distinct boosts', ['<div><b><i></|']],
        ['noMatch tag stacks', ['<div><span></aside>after|']],
        ['projected quote gap through a value', ['> <div dir="r|', '|>| t|l|"', '> <b>😀</b>']],
        ['nested quote gaps and mount boundaries', ['> > |<div>|', '|>| |>| \uDC00|', '|>| |>|']],
        ['comment overlay and prose backticks', ['> <!-- <sp|', '> comment -->|', '', '`<sp|`']],
        ['disabled prose keeps HTML and does not leak across the mount', ['|<div di|r=rt|l>|', '', 'prose <sp|'], 'disabled'],
        ['bare parser has neither stock source', ['|<div di|r=rtl>|', '', 'prose <sp|'], 'bare'],
    ]) {
        const {lines, positions} = unmark(marked);
        const extension = mode === 'disabled' ? disabled : mode === 'bare' ? commonmarkLanguage : bundle;
        const extensions = [EditorState.lineSeparator.of(separator),
            htmlLanguage.data.of({autocomplete: first}), extension, htmlLanguage.data.of({autocomplete: last})];
        const probes = positions.map(at => {
            const routes = [-1, 1].map(side => get(make(lines, extensions), at, side).map(source => {
                assert.ok(sourceIds.has(source));
                return sourceIds.get(source);
            }));
            // Create a fresh state per query to avoid Lezer cursor cache cross-talk.
            const results = routes[0].filter(id => id === 'html' || id === 'prose').map(id => [id, [false, true].map(explicit => {
                const state = make(lines, extensions);
                const result = (id === 'html' ? htmlSource : proseSource)(new CompletionContext(state, at, explicit));
                if (!result) return null;
                const options = result.options.map(({label, type, apply, boost = null}) => [units(label), type, units(apply), boost]);
                const key = JSON.stringify(options);
                if (!catalogs.has(key)) catalogs.set(key, catalogs.size);
                const validity = result.validFor ? samples.map(sample => result.validFor.test(sample)) : null;
                return {range: [result.from, result.to], catalog: catalogs.get(key), validity,
                    prefix: units(state.sliceDoc(result.from, result.to))};
            })]);
            return {at, routes, results};
        });
        queries.push({name, lines: lines.map(units), mode, probes});
    }
    emit({samples: samples.map(units), separator: units(separator), catalogs: [...catalogs.keys()].map(JSON.parse)});
    for (const row of queries) emit({completion: row});

    for (const [name, marked, key, mode = 'stock'] of [
        ['block opening tag', ['<div|'], '>'],
        ['closing an inline tag at its existing boundary', ['😀 text <b|>tail'], '>'],
        ['unmounted inline prefix does not claim the default edit', ['😀 text <b|'], '>'],
        ['slash reuses > and preserves the original name units', ['<div>', '<名😀-\uD800><|>tail'], '/'],
        ['opening tag closes on a projected second line', ['> <div', '>   title="😀\uDC00"|'], '>'],
        ['slash completes across a projected quote gap', ['> <div>', '>   <|'], '/'],
        ['typing at a quote-gap endpoint reroutes in the accepted tree', ['> <div>', '|> <b>tail'], '>'],
        ['before-side lookup in the excluded quote marker', ['> <div>', '>| <b>tail'], '>'],
        ['split a surrogate inside an attribute', ['<div title="\uD83D|\uDE00">'], '>'],
        ['void element', ['<div><img|'], '>'],
        ['already closed element', ['<div|></div>'], '>'],
        ['inert raw-text tag opens at its body boundary', ['<div><script type="text/plain"|'], '>'],
        ['an accepted inline tag becomes a second overlay', ['<div|', '', 'prose <b|'], '>'],
        ['accepted carets in HTML and code need separate routes', ['<div|', '', '`<b|`'], '>'],
        ['bare Markdown has no handler', ['<div|'], '>', 'bare'],
        ['disabled prose does not disable HTML input', ['<div|'], '>', 'disabled'],
        ['read-only handler declines', ['<div|'], '>', 'read-only'],
        ['default denied', ['<div|'], '>', 'deny'],
        ['generated close denied', ['<div|'], '>', 'deny-close'],
        ['accepted edit changes the name', ['<div|'], '>', 'rename'],
        ['accepted edit rewrites the name to raw units', ['<div><b|'], '>', 'raw-name'],
        ['accepted edit moves the tag out of its overlay', ['<div|'], '>', 'wrap'],
        ['accepted edit removes the key', ['<div|'], '>', 'remove-key'],
        ['accepted edit creates markup but the initial route was prose', ['prose <b|'], '>', 'unwrap'],
    ]) {
        const {lines, positions} = unmark(marked);
        const at = positions[0], hooks = [], steps = [];
        let rewrite = null;
        const extension = mode === 'disabled' ? disabled : mode === 'bare' ? commonmarkLanguage : bundle;
        const start = EditorState.create({doc: Text.of(lines),
            selection: EditorSelection.create(positions.map(pos => EditorSelection.cursor(pos))),
            extensions: [extension, EditorState.lineSeparator.of(separator),
                EditorState.allowMultipleSelections.of(true), EditorState.readOnly.of(mode === 'read-only'),
                EditorState.changeFilter.of(tr => !(mode === 'deny' && tr.isUserEvent('input.type') ||
                    mode === 'deny-close' && tr.isUserEvent('input.complete'))),
                EditorState.transactionFilter.of(tr => {
                    hooks.push(`filter:${tr.annotation(Transaction.userEvent)}`);
                    if (!tr.isUserEvent('input.type')) return tr;
                    const changes = {
                        rename: [{from: 1, to: at, insert: 'section'}],
                        'raw-name': [{from: at - 1, to: at, insert: '名😀-\uD800'}],
                        wrap: [{from: 0, insert: '`'}, {from: tr.newDoc.length, insert: '`'}],
                        'remove-key': [{from: at, to: at + 1, insert: ' '}],
                        unwrap: [{from: 0, to: tr.newDoc.length, insert: '<div>'}],
                    }[mode];
                    if (!changes) return tr;
                    const selection = mode === 'unwrap' ? {anchor: 5} : undefined;
                    rewrite = {changes: changes.map(({from, to = from, insert}) => [from, to, units(insert)]),
                        caret: selection?.anchor};
                    return [tr, {changes, selection, sequential: true}];
                }),
                EditorState.transactionExtender.of(tr => {hooks.push(`extend:${tr.annotation(Transaction.userEvent)}`); return null;}),
            ]});
        assert.deepEqual(start.facet(EditorView.inputHandler), mode === 'bare' ? [] : [autoCloseTags.value]);
        let batches = 0, accepted;
        const view = {
            state: start, composing: false, inputState: {composing: -1},
            dispatch(transactions) {
                batches++;
                for (const tr of Array.isArray(transactions) ? transactions : [transactions]) {
                    assert.equal(tr.startState, this.state);
                    this.state = tr.state;
                    accepted ??= tr.state;
                    steps.push({lines: this.state.doc.toJSON().map(units),
                        ranges: this.state.selection.ranges.map(r => [r.anchor, r.head, r.assoc]),
                        event: tr.annotation(Transaction.userEvent), scroll: !!tr.scrollIntoView});
                }
            },
        };
        assert(applyDOMChangeInner(view, {from: at, to: at, insert: Text.of([key])}, null));
        assert.equal(batches, 1);
        const htmlBefore = htmlLanguage.isActiveAt(start, at, -1);
        const acceptedHtml = accepted.selection.ranges.map(r => htmlLanguage.isActiveAt(accepted, r.head, -1));
        emit({input: {name, lines: lines.map(units), positions, key: units(key), mode,
            rewrite, htmlBefore, acceptedHtml, steps, hooks}});
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
