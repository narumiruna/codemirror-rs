// node crates/parity-tests/tests/fixtures/xml_unit_input_route.mjs <local-archive-root>
import assert from 'node:assert/strict';
import {appendFileSync, existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local npm archives');
const archives = resolve(process.argv[2]);
const scratch = mkdtempSync(join(tmpdir(), 'xml-unit-view-input-'));
const units = s => Array.from({length: s.length}, (_, i) => s.charCodeAt(i));
try {
    const {pins, load, install} = pinnedModules(archives, scratch, {offline: true});
    for (const {name, version} of pins.values()) {
        const path = join(archives, name.replace('/', '__'), `${name.split('/').at(-1)}-${version}.tgz`);
        assert(existsSync(path), `missing offline archive: ${path}`);
    }
    appendFileSync(install('@codemirror/view').url, '\nexport {applyDOMChangeInner};\n');
    const {applyDOMChangeInner} = await load('@codemirror/view');
    const {EditorSelection: S, EditorState, Text, Transaction} = await load('@codemirror/state');
    const {xmlLanguage, autoCloseTags, xml} = await load('@codemirror/lang-xml');
    const {yamlFrontmatter} = await load('@codemirror/lang-yaml');
    const {markdown} = await load('@codemirror/lang-markdown');
    const mount = (name, header, body, head, input, mode = 'plain', scope = 'mounted-support') => {
        const at = header.reduce((length, line) => length + line.length + 1, 0) + head;
        return [name, [...header, body], [[at, at]], [at, at], input, mode, scope];
    };
    const quote = (name, before, marked, input, mode, scope = 'markdown-support') => {
        const lines = ['Heading 😀\ud800', '', '> ```xml', ...before.map(l => `> ${l}`)];
        const at = lines.reduce((length, line) => length + line.length + 1, 0) + 2 + marked.indexOf('¦');
        return [name, [...lines, `> ${marked.replace('¦', '')}`, '> ```'], [[at, at]], [at, at], input, mode, scope];
    };
    assert.equal(pins.get('@codemirror/lang-xml').version, '6.1.0');
    assert.equal(pins.get('@codemirror/view').version, '6.44.0');
    for (const [name, lines, ranges, at, input, mode = 'plain', scope = 'standalone'] of [
        ['close after greater-than', ['<a'], [[2, 2]], [2, 2], '>'],
        ['complete a slash with exact name', ['<ns:😀><'], [[8, 8]], [8, 8], '/'],
        ['typed separator and content CR', ['<名\r', ''], [[4, 4]], [4, 4], '>'],
        ['duplicate two cursors across a stored break', ['<a', '<b'], [[2, 2], [5, 5]], [2, 2], '>'],
        ['routed insertion away from the main caret', ['<a'], [[0, 0]], [2, 2], '>'],
        ['nonempty source range', ['<a?'], [[2, 3]], [2, 3], '>'],
        ['literal in a comment with a lone surrogate', ['<!-- <a\udc00 -->'], [[7, 7]], [7, 7], '>'],
        ['filter denies ordinary typing', ['<a'], [[2, 2]], [2, 2], '>', 'deny'],
        ['filter edits the opening name before closure', ['<a'], [[2, 2]], [2, 2], '>', 'rename'],
        ['filter denies closure only', ['<a'], [[2, 2]], [2, 2], '>', 'deny-close'],
        ['read-only handler leaves routed typing to the host', ['<a'], [[2, 2]], [2, 2], '>', 'read-only'],
        mount('mounted close after greater-than', ['---', '---'], '<a', 2, '>'),
        mount('mounted exact UTF-16 shift', ['---', 'title: "😀\ud800"', '---'], '<名', 2, '>'),
        mount('mounted slash replaces existing end', ['---', '---'], '<a><>tail', 4, '/'),
        mount('mounted close sees the filtered name', ['---', '---'], '<a', 2, '>', 'rename'),
        mount('mounted filter denies closure only', ['---', '---'], '<a', 2, '>', 'deny-close'),
        mount('no auto-close without mounted support', ['---', '---'], '<a', 2, '>', 'plain', 'mounted-bare'),
        ['mounted support leaves header input alone', ['---', "title: '<a'", '---', '<a/>'], [[14, 14]], [14, 14], '>', 'plain', 'mounted-support'],
        quote('Markdown fence closes after greater-than', [], '<名¦', '>'),
        quote('Markdown second segment closes after slash', ['<a>'], '<¦>tail', '/'),
        quote('Markdown fence reads filtered tag name', [], '<a¦', '>', 'rename'),
        quote('Markdown fence allows filter to deny closure', [], '<a¦', '>', 'deny-close'),
        quote('Markdown fence without XML support uses default', [], '<a¦', '>', 'plain', 'markdown-bare'),
        ['Markdown XML support leaves prose unchanged', ['prose <a', '', '```xml', '<b/>', '```'], [[8, 8]], [8, 8], '>', 'plain', 'markdown-support'],
        ['Markdown XML handler also closes accepted HTML at the second caret', ['```xml', '<a', '```', '', 'prose <b'], [[9, 9], [23, 23]], [9, 9], '>', 'plain', 'markdown-support'],
    ]) {
        const steps = [], hooks = [];
        let batches = 0;
        const lang = scope === 'standalone' ? [xmlLanguage, autoCloseTags] :
            scope.startsWith('markdown-') ? markdown({defaultCodeLanguage: scope === 'markdown-support' ? xml() : xmlLanguage}) :
            yamlFrontmatter({content: scope === 'mounted-support' ? xml() : xmlLanguage});
        const config = [lang, EditorState.allowMultipleSelections.of(true),
            EditorState.lineSeparator.of('||'), EditorState.readOnly.of(mode === 'read-only'),
            EditorState.changeFilter.of(tr => !(mode === 'deny' && tr.isUserEvent('input.type') ||
                mode === 'deny-close' && tr.isUserEvent('input.complete'))),
            EditorState.transactionFilter.of(tr => {
                hooks.push(`filter:${tr.annotation(Transaction.userEvent)}`);
                return mode === 'rename' && tr.isUserEvent('input.type') ?
                    [tr, {changes: {from: at[0] - 1, to: at[0], insert: 'z'}, sequential: true}] : tr;
            }),
            EditorState.transactionExtender.of(tr => {hooks.push(`extend:${tr.annotation(Transaction.userEvent)}`); return null;}),
        ];
        const view = {
            state: EditorState.create({doc: Text.of(lines),
                selection: S.create(ranges.map(([a, h]) => S.range(a, h))), extensions: config}),
            composing: false, inputState: {composing: -1},
            dispatch(moves) {
                batches++;
                for (const tr of Array.isArray(moves) ? moves : [moves]) {
                    assert.equal(tr.startState, this.state);
                    this.state = tr.state;
                    steps.push({lines: this.state.doc.toJSON().map(units),
                        ranges: this.state.selection.ranges.map(r => [r.anchor, r.head, r.assoc]),
                        event: tr.annotation(Transaction.userEvent), changes: tr.changes.toJSON(),
                        scroll: !!tr.scrollIntoView});
                }
            },
        };
        assert(applyDOMChangeInner(view, {from: at[0], to: at[1], insert: Text.of([input])}, null));
        assert.equal(batches, 1);
        // The change wire may contain isolated surrogates; encode every inserted string as code units.
        for (const step of steps) step.changes = step.changes.map(segment =>
            Array.isArray(segment) ? [segment[0], ...segment.slice(1).map(units)] : segment);
        console.log(JSON.stringify({name, lines: lines.map(units), ranges, at, input: units(input), mode, steps, hooks,
            ...(scope === 'standalone' ? {} : {scope})}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
