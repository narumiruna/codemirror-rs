// node crates/parity-tests/tests/fixtures/xml_utf16_close_tags.mjs <local-archive-root>
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local npm archives');
const archives = resolve(process.argv[2]);
const scratch = mkdtempSync(join(tmpdir(), 'xml-utf16-close-tags-'));
const units = s => Array.from({length: s.length}, (_, i) => s.charCodeAt(i));
const emit = row => console.log(JSON.stringify(row));

try {
    const {pins, load} = pinnedModules(archives, scratch);
    // Fail before the loader can download a missing archive.
    for (const {name, version} of pins.values()) {
        const file = join(archives, name.replace('/', '__'), `${name.split('/').at(-1)}-${version}.tgz`);
        assert(existsSync(file), `missing offline archive: ${file}`);
    }
    const {autoCloseTags, xmlLanguage: xml} = await load('@codemirror/lang-xml');
    assert.equal(pins.get('@codemirror/lang-xml').version, '6.1.0');
    const {jsonLanguage: json} = await load('@codemirror/lang-json');
    const {defineLanguageFacet, languageDataProp, syntaxTreeAvailable} = await load('@codemirror/language');
    const {EditorSelection, EditorState, Prec, Text, Transaction} = await load('@codemirror/state');
    const {EditorView} = await load('@codemirror/view');
    const strict = xml.configure({strict: true});
    const otherData = xml.configure({props: [languageDataProp.add(type =>
        type.isTop ? defineLanguageFacet() : undefined)]});
    const jsonWithXmlData = json.configure({props: [languageDataProp.add(type =>
        type.isTop ? xml.data : undefined)]});
    const languages = {xml, strict, otherData, none: [], shadowed: [strict, Prec.high(json)],
        spoofed: [strict, Prec.high(jsonWithXmlData)]};
    const handler = EditorState.create({extensions: [autoCloseTags]}).facet(EditorView.inputHandler)[0];

    for (const [name, marked, input, options = {}] of [
        ['lone high in malformed opener, use recovered name', ['😀<\ud800:r¦'], '>'],
        ['lone low alone yields no TagName', ['<\udc00><¦>tail'], '/'],
        ['paired name and literal replacement character', ['<ns:😀�><¦>>'], '/'],
        ['split pair in a malformed opener needs no close', ['<\ud83d¦\ude00>'], '>'],
        ['accepted batch splits a pair at the main caret', ['<a¦', '<!--\ud83d¦\ude00-->'], '>', {main: 1}],
        ['stored breaks, literal CRLF and LF, custom separator', ['<名\r\nx="a\rB\nC"', '¦>尾', ''], '>',
            {separator: '||'}],
        ['slash at a stored line next to content LF', ['<名><!--\udc00-->\r\n', '<¦>tail\n'], '/', {separator: '\r\n'}],
        ['completion string uses the configured separator', ['<x-¦'], '>', {separator: '->'}],
        ['slash uses the raw insertion length for its caret', ['<x-><¦01234'], '/', {separator: '->'}],
        ['slash raw caret outside the result is rejected', ['<x-><¦'], '/', {separator: '->'}],
        ['typed separator becomes a stored break, not a delimiter', ['<a¦'], '>', {separator: '>'}],
        ['existing close blocks a new one', ['<\ud800¦</\ud800>'], '>'],
        ['literal replacement character is a name', ['<�¦'], '>'],
        ['mismatch uses the recovered parent', ['<a></b¦>'], '>'],
        ['mismatch inside a closed element is blocked', ['<a></b¦</a>'], '>'],
        ['XML has no HTML void rule', ['<br¦'], '>'],
        ['self-close is blocked', ['<a/¦'], '>'],
        ['attribute is blocked', ['<a x="<¦">'], '/'],
        ['comment is blocked', ['<!-- <a¦ -->'], '>'],
        ['space between < and / is blocked', ['<a>< ¦'], '/'],
        ['name to the right of slash is blocked', ['<a><¦ b>'], '/'],
        ['one preview includes all typed slashes before completion', ['<a><¦', '<b><¦', 'plain¦'], '/', {main: 1}],
        ['map several closer edits and an unhandled caret', ['<名¦', '<😀¦', 'plain¦'], '>', {main: 2}],
        ['secondary reverse selection is replaced; main need not close', ['<a¦?', 'plain¦'], '>',
            {main: 1, replace: 0}],
        ['nonempty main selection is blocked', ['<a¦?', '<b¦'], '>', {replace: 0}],
        ['collapsed single selection policy', ['<a¦', '<b¦'], '>', {main: 1, multiple: false}],
        ['read-only is blocked before strict parse', ['😀<a><¦/a>'], '/', {mode: 'strict', readOnly: true}],
        ['unrelated input is blocked', ['<a¦'], '>>'],
        ['no language is blocked', ['<a¦'], '>', {mode: 'none'}],
        ['shadowed strict XML is blocked', ['"<a¦"'], '>', {mode: 'shadowed'}],
        ['non-XML parser with the stock XML facet cannot close', ['"<a¦"'], '>', {mode: 'spoofed'}],
        ['replacement root data is not the stock XML facet', ['<a¦'], '>', {mode: 'otherData'}],
        ['strict preview error uses unit offsets', ['😀<a><¦/a>'], '/', {mode: 'strict'}],
        ['strict valid preview needs no close', ['😀<a></a>¦'], '>', {mode: 'strict'}],
    ]) {
        const {main = 0, replace = -1, mode = 'xml', separator = null,
            readOnly = false, multiple = true} = options;
        const ranges = [];
        let pos = 0;
        const lines = marked.map(line => {
            const parts = line.split('¦');
            for (const part of parts.slice(0, -1)) {
                pos += part.length;
                ranges.push([pos + Number(ranges.length === replace), pos]);
            }
            pos += parts.at(-1).length + 1;
            return parts.join('');
        });
        const state = EditorState.create({doc: Text.of(lines),
            selection: EditorSelection.create(ranges.map(([anchor, head]) => EditorSelection.range(anchor, head)), main),
            extensions: [languages[mode], EditorState.readOnly.of(readOnly),
                EditorState.allowMultipleSelections.of(multiple),
                separator === null ? [] : EditorState.lineSeparator.of(separator)]});
        let dispatched, calls = 0;
        const view = {state, composing: false, dispatch(batch) { dispatched = batch; }};
        const {from, to} = state.selection.main;
        const base = () => {
            assert.equal(++calls, 1);
            const tr = state.update(state.replaceSelection(input), {userEvent: 'input.type', scrollIntoView: true});
            assert(syntaxTreeAvailable(tr.state, tr.newDoc.length), `${name}: preview tree is incomplete`);
            return tr;
        };
        let outcome = null;
        try {
            const handled = handler(view, from, to, input, base);
            assert.equal(handled, !!dispatched);
            if (handled) {
                const [first, last] = dispatched;
                assert.equal(dispatched.length, 2);
                assert.equal(first.startState, state);
                assert.equal(last.startState, first.state);
                assert.equal(first.annotation(Transaction.userEvent), 'input.type');
                const after = last.state;
                const changes = [];
                first.changes.compose(last.changes).iterChanges((from, to, start, end, insert) =>
                    changes.push([from, to, insert.toJSON().map(units)]));
                outcome = {lines: after.doc.toJSON().map(units), rendered: units(after.sliceDoc()),
                    ranges: after.selection.ranges.map(r => [r.anchor, r.head, r.assoc, r.bidiLevel, r.goalColumn ?? null]),
                    main: after.selection.mainIndex, changes,
                    event: last.annotation(Transaction.userEvent), scroll: last.scrollIntoView};
            }
        } catch (error) {
            const strictOffset = error instanceof SyntaxError && /^No parse at (\d+)$/.exec(error.message);
            if (strictOffset) outcome = {strictOffset: Number(strictOffset[1])};
            else if (error instanceof RangeError && /^Selection points outside of document/.test(error.message))
                outcome = {invalidSelection: true};
            else throw error;
        }
        emit({name, lines: lines.map(units), ranges, main, multiple, mode, readOnly,
            input: units(input), separator: separator === null ? [] : units(separator), outcome});
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
