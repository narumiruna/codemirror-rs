// node unit_tag_input_route.mjs <offline npm archives>
import assert from 'node:assert/strict';
import {appendFileSync, existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide offline npm archives');
const archives = resolve(process.argv[2]);
const scratch = mkdtempSync(join(tmpdir(), 'html-unit-input.'));
const units = s => s.split('').map(unit => unit.charCodeAt(0));
try {
    const {pins, load, install} = pinnedModules(archives, scratch);
    for (const {name, version, tarball} of pins.values()) {
        const file = tarball?.split('/').at(-1) ?? `${name.split('/').at(-1)}-${version}.tgz`;
        assert(existsSync(join(archives, name.replace('/', '__'), file)));
    }
    appendFileSync(install('@codemirror/view').url, '\nexport {applyDOMChangeInner};\n');
    const {applyDOMChangeInner} = await load('@codemirror/view');
    const {EditorSelection, EditorState, Text, Transaction} = await load('@codemirror/state');
    const {htmlLanguage, autoCloseTags} = await load('@codemirror/lang-html');
    const js = await load('@codemirror/lang-javascript');
    for (const [name, marked, input, mode = 'plain', language = 'html'] of [
        ['opening tag', ['<section|'], '>'],
        ['opening tag with original surrogate name', ['😀 <x-\ud800|'], '>'],
        ['slash completes a supplementary name', ['<名😀><|'], '/'],
        ['slash reuses an existing greater-than', ['<x><|>tail'], '/'],
        ['void element stays void', ['<img|'], '>'],
        ['upper-case void element', ['<BR|'], '>'],
        ['already closed repeated names', ['<div><div|></div></div>'], '>'],
        ['missing outer close with repeated names', ['<div><div|></div>'], '>'],
        ['inside a quoted attribute', ['<p title="text| more">x</p>'], '>'],
        ['inside a mounted stylesheet', ['<style>a{content:"😀|"}</style>'], '>'],
        ['opens a stylesheet before the CSS body exists', ['<style|'], '>'],
        ['two carets with a stored line break', ['<a|', '<b|'], '>'],
        ['ordinary typing denied', ['<a|'], '>', 'deny'],
        ['filter rewrites the opening name before closure', ['<a|'], '>', 'rename'],
        ['filter denies generated close only', ['<a|'], '>', 'deny-close'],
        ['read-only handler declines', ['<a|'], '>', 'read-only'],
        ['bare attachment does not close tags', ['<a|'], '>', 'bare'],
        ['JSX opening tag', ['const x = <Component|'], '>', 'plain', 'jsx'],
        ['JSX member spelling with a supplementary prefix', ['const a = "😀\ud800"; const x = <UI.Row|'], '>', 'plain', 'jsx'],
        ['JSX namespaced tag', ['const x = <svg:path|'], '>', 'plain', 'jsx'],
        ['JSX fragment opening', ['const x = <|'], '>', 'plain', 'jsx'],
        ['JSX fragment slash', ['const x = <><|'], '/', 'plain', 'jsx'],
        ['JSX named slash', ['const x = <X><|'], '/', 'plain', 'jsx'],
        ['JSX self closing tag', ['const x = <X/|'], '>', 'plain', 'jsx'],
        ['JSX quoted value does not close the tag', ['const x = <X title="hi|!" />'], '>', 'plain', 'jsx'],
        ['JSX followed by a closing tag', ['const x = <X|</X>'], '>', 'plain', 'jsx'],
        ['TSX type arguments within the opening tag', ['const x = <Item<Model>|'], '>', 'plain', 'tsx'],
        ['JSX filter rewrites the name before closing', ['const x = <x|'], '>', 'rename', 'jsx'],
        ['JSX filter removes the generated close', ['const x = <x|'], '>', 'deny-close', 'jsx'],
        ['plain JavaScript has no JSX node', ['const x = <X|'], '>', 'plain', 'plain-js'],
        ['JSX tag within a script mount', ['<script type="text/jsx">const x = <X|</script>'], '>', 'plain', 'mounted-jsx'],
    ]) {
        const ranges = [];
        let start = 0;
        const lines = marked.map(line => {
            let text = '';
            for (const unit of line.split('')) {
                if (unit === '|') ranges.push([start + text.length, start + text.length]);
                else text += unit;
            }
            start += text.length + 1;
            return text;
        });
        const [from, to] = ranges[0];
        const hooks = [], steps = [];
        const parser = {html: htmlLanguage, jsx: js.jsxLanguage, tsx: js.tsxLanguage,
            'plain-js': js.javascriptLanguage, 'mounted-jsx': htmlLanguage}[language];
        const handler = language === 'html' ? autoCloseTags : js.autoCloseTags;
        const extension = [parser, mode === 'bare' ? [] : handler,
            EditorState.allowMultipleSelections.of(true), EditorState.lineSeparator.of('||'),
            EditorState.readOnly.of(mode === 'read-only'),
            EditorState.changeFilter.of(tr => !(mode === 'deny' && tr.isUserEvent('input.type') ||
                mode === 'deny-close' && tr.isUserEvent('input.complete'))),
            EditorState.transactionFilter.of(tr => {
                hooks.push(`filter:${tr.annotation(Transaction.userEvent)}`);
                return mode === 'rename' && tr.isUserEvent('input.type') ?
                    [tr, {changes: {from: from - 1, to: from, insert: 'z'}, sequential: true}] : tr;
            }),
            EditorState.transactionExtender.of(tr => {hooks.push(`extend:${tr.annotation(Transaction.userEvent)}`); return null;}),
        ];
        let batches = 0;
        const view = {
            state: EditorState.create({doc: Text.of(lines),
                selection: EditorSelection.create(ranges.map(([a, h]) => EditorSelection.range(a, h))), extensions: extension}),
            composing: false, inputState: {composing: -1},
            dispatch(transactions) {
                batches++;
                for (const tr of Array.isArray(transactions) ? transactions : [transactions]) {
                    assert.equal(tr.startState, this.state);
                    this.state = tr.state;
                    steps.push({lines: this.state.doc.toJSON().map(units),
                        ranges: tr.state.selection.ranges.map(r => [r.anchor, r.head, r.assoc]),
                        event: tr.annotation(Transaction.userEvent), scroll: !!tr.scrollIntoView});
                }
            },
        };
        assert(applyDOMChangeInner(view, {from, to, insert: Text.of([input])}, null));
        assert.equal(batches, 1);
        console.log(JSON.stringify({name, lines: lines.map(units), ranges, at: [from, to], input: units(input), mode, language, steps, hooks}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
