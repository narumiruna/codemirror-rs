// node complete_any_word_utf16.mjs <offline npm archives>
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide offline npm archives');
const archives = resolve(process.argv[2]);
const scratch = mkdtempSync(join(tmpdir(), 'complete-any-word-units.'));
const units = str => str.split('').map(unit => unit.charCodeAt(0));
const samples = ['', 'foo', 'a-b', '\ud800x', 'x\udc00', '𐐀Ⅳ', 'x\ny', '😀', '[\\]'];
try {
    const {load, pins} = pinnedModules(archives, scratch);
    for (const {name, version, tarball} of pins.values()) {
        const file = tarball?.split('/').at(-1) ?? `${name.split('/').at(-1)}-${version}.tgz`;
        assert(existsSync(join(archives, name.replace('/', '__'), file)));
    }
    const {EditorState, Text} = await load('@codemirror/state');
    const {CompletionContext, completeAnyWord} = await load('@codemirror/autocomplete');
    for (const [name, lines, position, explicit, extras = []] of [
        ['ordered repeated words across stored breaks', ['foo fox 😀f', 'foo 𐐀Ⅳ a_b'], 2, false],
        ['position inside a pair', ['x𐐀y other', 'word'], 2, true],
        ['supplementary letters and numeric classes', ['𐐀Ⅳ foo\udc00bar'], 3, false],
        ['first positional alphabet, including a lone high surrogate', ['a-\ud800x [-\\] foo', 'foo a-b'], 4, false, ['-\ud800[\\]', '\udc00']],
        ['literal LF can be part of one word; a stored break cannot', ['x\ny', 'x', 'y'], 2, false, ['\n']],
        ['no implicit prefix', ['lead 😀 tail'], 7, false],
        ['explicit miss has an empty prefix', ['lead 😀 tail'], 7, true],
        ['prefix window cuts a pair', [`𐐀${'x'.repeat(249)}`, 'tail'], 251, false],
        ['bounded flat list', null, 0, true],
    ]) {
        const state = EditorState.create({
            doc: Text.of(lines ?? [Array.from({length: 2100}, (_, i) => `w${i}`).join(' ')]),
            extensions: EditorState.languageData.of(() => extras.map(wordChars => ({wordChars}))),
        });
        const result = completeAnyWord(new CompletionContext(state, position, explicit));
        let output = null;
        if (result) {
            const valid = new RegExp(`^(?:${result.validFor.source})$`, result.validFor.flags);
            const options = result.options.map(item => [units(item.label), item.type]);
            output = [result.from, result.to ?? null, lines ? options : [options.length, options.slice(0, 4), options.slice(-4)],
                samples.map(sample => valid.test(sample))];
        }
        console.log(JSON.stringify({name, lines: lines?.map(units) ?? null, position, explicit, extras: extras.map(units), samples: samples.map(units), output}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
