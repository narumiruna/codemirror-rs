// node template_unit_tag_input.mjs <offline npm archives>
import assert from 'node:assert/strict';
import {appendFileSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide offline npm archives');
const scratch = mkdtempSync(join(tmpdir(), 'template-tag-input.'));
const units = text => text.split('').map(unit => unit.charCodeAt(0));
try {
    const {install, load} = pinnedModules(resolve(process.argv[2]), scratch, {offline: true});
    // Expose the real DOM input route without constructing a browser view.
    appendFileSync(install('@codemirror/view').url, '\nexport {applyDOMChangeInner};\n');
    const {applyDOMChangeInner, EditorView} = await load('@codemirror/view');
    const {EditorSelection, EditorState, Text, Transaction, Compartment} = await load('@codemirror/state');
    const {syntaxTree} = await load('@codemirror/language');
    const {autoCloseTags, htmlLanguage} = await load('@codemirror/lang-html');
    const {vue, vueLanguage} = await load('@codemirror/lang-vue');
    const {angular, angularLanguage} = await load('@codemirror/lang-angular');
    const {xmlLanguage} = await load('@codemirror/lang-xml');

    for (const [language, bundle, syntax, other, attr] of [
        ['vue', vue(), vueLanguage, angular(), ':foo'],
        ['angular', angular(), angularLanguage, vue(), '[foo]'],
    ]) for (const [name, marked, key, mode = 'plain'] of [
        ['open within host markup', ['<main><Section|'], '>'],
        ['slash preserves UTF-16 name and reuses >', ['😀\udc00 <名😀-\ud800><|>tail'], '/'],
        ['open with lone surrogate and stored line break', ['prefix\ud800', '<x-\udc00|'], '>'],
        ['self-closing dialect', ['<widget/|'], '>'],
        ['void element', ['<img|'], '>'],
        ['upper-case void element follows tag spelling', ['<IMG|'], '>'],
        ['already closed repeated names', ['<div><div|></div></div>'], '>'],
        ['inside mounted template text', ['<p>literal |text</p>'], '>'],
        ['inside mounted interpolation', ['<p>{{ a | b }}</p>'], '>'],
        ['inside a template attribute', [`<x ${attr}="x | y">`], '>'],
        ['at the end of the template attribute', [`<x ${attr}="x"|`], '>'],
        ['after space following the template attribute', [`<x ${attr}="x" |`], '>'],
        ['end of ordinary attribute containing interpolation', ['<x title="{{ x }}"|'], '>'],
        ['inside stock CSS attribute', ['<x style="color:|red">'], '>'],
        ['inside stock JS attribute', ['<x onclick="a | b">'], '>'],
        ['inside stock CSS body', ['<style>a{content:"|"}</style>'], '>'],
        ['inside stock JSX body', ['<script type="text/jsx">let x = <X|</script>'], '>'],
        ['script body left boundary', ['<script>|let a</script>'], '>'],
        ['script body right boundary', ['<script>let a|</script>'], '>'],
        ['open before CSS body exists', ['<style|'], '>'],
        ['open before JS body exists', ['<script|'], '>'],
        ['open a raw tag with a template attribute', [`<script ${attr}="x"|`], '>'],
        ['raw body follows a mounted attribute', [`<script ${attr}="x">|a</script>`], '>'],
        ['slash when a close already exists', ['<x><|</x>'], '/'],
        ['slash after mounted interpolation', ['<x>{{ y }}<|'], '/'],
        ['primary markup, secondary mounted', ['<x|', '<p>{{ a | }}</p>'], '>'],
        ['primary mounted, secondary markup', ['<p>{{ a | }}</p>', '<x|'], '>'],
        ['two markup carets', ['<x|', '<y|'], '>'],
        ['replacement is not auto-closed', ['<x|.¦'], '>'],
        ['other key passes', ['<x|'], '>>'],
        ['syntax only', ['<x|'], '>', 'bare'],
        ['read-only', ['<x|'], '>', 'read-only'],
        ['default denied', ['<x|'], '>', 'deny'],
        ['generated close denied', ['<x|'], '>', 'deny-close'],
        ['uses rewritten opening name', ['<x|'], '>', 'rename'],
        ['uses accepted EndTag at a new script body boundary', ['<x|'], '>', 'raw-name'],
        ['does not close if default removes >', ['<x|'], '>', 'remove-key'],
        ['uses accepted mounted syntax, not original tag', ['<x|'], '>', 'wrap'],
        ['accepting markup does not change original mount route', ['<script>let x = <X|</script>'], '>', 'unwrap'],
        ['uses accepted language after a switch', ['<x|'], '>', 'switch'],
        ['upstream also accepts EndTag after switching to XML', ['<x|'], '>', 'switch-xml'],
    ]) {
        const ranges = [];
        let offset = 0;
        const lines = marked.map(line => {
            let text = '';
            for (const unit of line.split('')) {
                if (unit === '|') ranges.push([offset + text.length, offset + text.length]);
                else if (unit === '¦') ranges.at(-1)[1] = offset + text.length;
                else text += unit;
            }
            offset += text.length + 1;
            return text;
        });
        const [from, to] = ranges[0];
        const slot = new Compartment(), hooks = [], steps = [];
        const replacement = {rename: {from: from - 1, to: from, insert: 'z'},
            'raw-name': {from: from - 1, to: from, insert: 'script'},
            'remove-key': {from, to: from + 1, insert: ' '},
            wrap: {from: 0, to: 0, insert: '<script>'},
            unwrap: {from: 0, to: from + 1 + '</script>'.length, insert: '<x>'}}[mode];
        const start = EditorState.create({doc: Text.of(lines),
            selection: EditorSelection.create(ranges.map(([a, h]) => EditorSelection.range(a, h))),
            extensions: [slot.of(mode === 'bare' ? syntax : bundle),
                EditorState.allowMultipleSelections.of(true), EditorState.lineSeparator.of('||'),
                EditorState.readOnly.of(mode === 'read-only'),
                EditorState.changeFilter.of(tr => !(mode === 'deny' && tr.isUserEvent('input.type') ||
                    mode === 'deny-close' && tr.isUserEvent('input.complete'))),
                EditorState.transactionFilter.of(tr => {
                    hooks.push(`filter:${tr.annotation(Transaction.userEvent)}`);
                    if (!tr.isUserEvent('input.type')) return tr;
                    if (replacement) return [tr, {changes: replacement, sequential: true,
                        selection: mode === 'unwrap' ? EditorSelection.cursor(3) : undefined}];
                    if (mode === 'switch' || mode === 'switch-xml')
                        return [tr, {effects: slot.reconfigure(mode === 'switch' ? other : xmlLanguage)}];
                    return tr;
                }),
                EditorState.transactionExtender.of(tr => {
                    hooks.push(`extend:${tr.annotation(Transaction.userEvent)}`);
                    return null;
                }),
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
                        ranges: tr.state.selection.ranges.map(r => [r.anchor, r.head, r.assoc]),
                        event: tr.annotation(Transaction.userEvent), scroll: tr.scrollIntoView});
                }
            },
        };
        assert(applyDOMChangeInner(view, {from, to, insert: Text.of([key])}, null));
        assert.equal(batches, 1);
        // Inspect the trees after the handler has run. A resolveInner lookup
        // before input can warm Lezer's node cache and change boundary lookups.
        const htmlBefore = htmlLanguage.isActiveAt(start, from, -1);
        const acceptedNodes = accepted.selection.ranges.map(r => syntaxTree(accepted).resolveInner(r.head, -1).name);
        const acceptedHtml = accepted.selection.ranges.map(r => htmlLanguage.isActiveAt(accepted, r.head, -1));
        console.log(JSON.stringify({language, name, lines: lines.map(units), ranges, at: [from, to],
            input: units(key), mode, htmlBefore, acceptedNodes, acceptedHtml, steps, hooks}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
