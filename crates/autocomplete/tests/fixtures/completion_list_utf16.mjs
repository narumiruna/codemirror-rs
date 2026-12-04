// node crates/autocomplete/tests/fixtures/completion_list_utf16.mjs <local-archive-root>
import assert from 'node:assert/strict';
import {appendFileSync, existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local npm archives');
const archives = resolve(process.argv[2]);
const [{CompletionContext, checkValid, completeFromList}, {EditorState, Text}] = await (async () => {
    const scratch = mkdtempSync(join(tmpdir(), 'unit-completion-list-'));
    try {
        const {pins, install, load} = pinnedModules(archives, scratch);
        assert.equal(pins.get('@codemirror/autocomplete').version, '6.20.4');
        assert.equal(pins.get('@codemirror/state').version, '6.7.6');
        for (const {name, version} of pins.values()) {
            const path = join(archives, name.replace('/', '__'), `${name.split('/').at(-1)}-${version}.tgz`);
            assert(existsSync(path), `missing offline archive: ${path}`);
        }
        appendFileSync(install('@codemirror/autocomplete').url, '\nexport {checkValid};\n');
        return await Promise.all([load('@codemirror/autocomplete'), load('@codemirror/state')]);
    } finally {
        rmSync(scratch, {recursive:true, force:true});
    }
})();

const encode = text => text.replace(/([\s\S])\1*/g, (run, unit) =>
    `${unit.charCodeAt(0).toString(16)}${run.length > 1 ? `*${run.length}` : ''},`).slice(0, -1);
const fields = (name, doc, separator, labels) => [name, Array.isArray(doc) ? 'lines' : 'raw',
    (Array.isArray(doc) ? doc : [doc]).map(encode).join(';'),
    separator == null ? '-' : encode(separator), labels.length ? labels.map(encode).join(';') : '-'];
const make = (doc, separator) => EditorState.create({
    doc: Array.isArray(doc) ? Text.of(doc) : doc,
    extensions: separator == null ? [] : EditorState.lineSeparator.of(separator),
});
const mixed = 'a\ud83d\ude00\ud800|\udc00';
const sep = '\ud800|';
console.log('# Autocomplete 6.20.4 / State 6.7.6; hexadecimal UTF-16 units, *count for repeated units');
for (const [name, doc, separator, labels, at] of [
    ['word', 'é _Az9!', null, ['abc', 'axy'], 6],
    ['word-miss', ['a\n'], null, ['abc'], 2],
    ['pair-end', 'é 😀z', null, ['😀tail'], 3],
    ['pair-start', 'é 😀z', null, ['\ude00tail'], 4],
    ['lone-units', ['!\ud800x\udc00z'], null, ['\ud800x\udc00'], 4],
    ['class-union', ['!a🐀z'], null, ['a😀', '!𐐀'], 4],
    ['tail-miss', ['!a😄z'], null, ['a😀', '!𐐀'], 4],
    ['empty-label', 'a_', null, [''], 2],
    ['empty-list', 'a_', null, [], 2],
    ['empty-doc', '', null, [], 0],
    ['literal-crlf', `p${sep}a\r\ny`, sep, ['a\r\ny'], 6],
    ['literal-separator', [`a${sep}z`], sep, [`a${sep}z`], 4],
    ['stored-break-before', `a${sep}x`, sep, [`a${sep}x`], 1],
    ['stored-break-after', `a${sep}x`, sep, [`a${sep}x`], 3],
    ['window-249', '😀' + 'a'.repeat(247), null, ['😀a'], 249],
    ['window-250', '😀' + 'a'.repeat(248), null, ['😀a'], 250],
    ['window-251-keep-low', '😀' + 'a'.repeat(249), null, ['\ude00a'], 251],
    ['window-251-drop-high', '😀' + 'a'.repeat(249), null, ['😀a'], 251],
    ['window-word', ['a' + 'x'.repeat(300)], null, ['abc'], 301],
]) {
    const state = make(doc, separator);
    if (name === 'window-251-keep-low') {
        assert.deepEqual(new CompletionContext(state, at, false).matchBefore(/[\s\S]+/),
            {from: 1, to: 251, text: '\ude00' + 'a'.repeat(249)});
    }
    const options = labels.map((label, i) => i % 2 ? {label, detail: 'object option'} : label);
    const source = completeFromList(options);
    const [implicit, explicit] = [false, true].map(explicit => {
        const result = source(new CompletionContext(state, at, explicit));
        if (result == null) return '-';
        assert.deepEqual(Object.keys(result), ['from', 'options', 'validFor']);
        assert.deepEqual(result.options.map(o => o.label), labels);
        if (typeof options[1] === 'object') assert.equal(result.options[1], options[1]);
        assert.ok(result.from >= state.doc.lineAt(at).from);
        return `${result.from}:${at}/${encode(state.sliceDoc(result.from, at))}`;
    });
    console.log(['query', ...fields(name, doc, separator, labels), at, implicit, explicit].join('\t'));
}

for (const [name, doc, separator, labels, from, to] of [
    ['separator-reject', ['a', 'x'], '::', ['a\nx'], 0, 3],
    ['pair-end', '😀', null, ['😀x'], 0, 1],
    ['pair-start', '😀', null, ['\ude00x'], 1, 2],
    ['lone-low-as-tail', 'a\udc00', null, [mixed], 0, 2],
    ['low-not-first', 'a\udc00', null, [mixed], 1, 2],
    ['not-replacement', 'a\ufffd', null, [mixed], 0, 2],
    ['separator-accept', ['a', '\udc00'], sep, [mixed], 0, 3],
    ['default-lf-accept', ['a', '\udc00'], null, ['a\n\udc00'], 0, 3],
    ['literal-crlf', ['a\r\n'], sep, ['a\r\n'], 0, 3],
    ['word-anchored', '!a', null, ['abc'], 0, 2],
    ['word-trailing-lf', ['a\n'], null, ['abc'], 0, 2],
    ['word-empty', '', null, ['abc'], 0, 0],
    ['mixed-empty', '', null, [mixed], 0, 0],
    ['no-validity-window', 'a'.repeat(251), null, ['abc'], 0, 251],
]) {
    const state = make(doc, separator);
    const {validFor} = completeFromList(labels)(new CompletionContext(state, 0, true));
    const value = state.sliceDoc(from, to);
    console.log(['valid', ...fields(name, doc, separator, labels), from, to, encode(value),
        Number(checkValid(validFor, state, from, to))].join('\t'));
}
