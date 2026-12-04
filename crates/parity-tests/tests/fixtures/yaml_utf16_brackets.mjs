// node crates/parity-tests/tests/fixtures/yaml_utf16_brackets.mjs <local-archive-root>
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local npm archives');
const archives = resolve(process.argv[2]);
const scratch = mkdtempSync(join(tmpdir(), 'yaml-unit-brackets-'));
try {
    const {pins, load} = pinnedModules(archives, scratch);
    assert.equal(pins.get('@codemirror/lang-yaml').version, '6.1.3');
    for (const {name, version} of pins.values()) {
        const path = join(archives, name.replace('/', '__'), `${name.split('/').at(-1)}-${version}.tgz`);
        assert(existsSync(path), `missing offline archive: ${path}`);
    }
    const {EditorState, Text} = await load('@codemirror/state');
    const {bracketMatchingHandle, matchBrackets} = await load('@codemirror/language');
    const {closeBrackets, insertBracket} = await load('@codemirror/autocomplete');
    const {yaml, yamlLanguage} = await load('@codemirror/lang-yaml');
    const units = s => Array.from({length:s.length}, (_, i) => s.charCodeAt(i));
    const defaults = [closeBrackets(), EditorState.lineSeparator.of('||')];
    const withParentHandles = yamlLanguage.configure({props: [
        bracketMatchingHandle.add({'}': node => node.parent, ']': node => node.parent?.parent}),
    ]});
    const wrap = match => match ? [match.start.from, match.start.to, match.end?.from ?? null,
        match.end?.to ?? null, match.matched] : null;
    for (const [name, lines, probes, ancestorHandles = false] of [
        ['flow delimiters do not match brackets inside quoted values', ['root: ["x ] 😀", {more: "[ y", k: [1, 2]}]'],
            [[line => line.indexOf('"'), '"'], [line => line.indexOf('] '), '"']]],
        ['incomplete flow with stored break and literal CRLF', ['k: {foo: "[ \r\n😀 ]",',' q: [1, 2]'], []],
        ['quote start and interior keep exact surrogate unit positions', ['a: "😀 [ x"', "b: ' 😀 ['"],
            [[line => line.indexOf('😀') + 1, '"'], [line => line.indexOf('[ ')+1, '"'],
             [line => line.indexOf("'"), "'"], [line => line.lastIndexOf('😀')+1, "'"]]],
        ['plain key, comment, and lone units', ['x: [1, 2] # [x]', 'y: "\ud800 [ \udc00 ]"'],
            [[line => line.indexOf('\ud800') + 1, '"']]],
        ['ancestor handles on two nested closing delimiters', ['k: {a: [😀, 1],', '    b: {x: 2}}'], [], true],
    ]) {
        const state = EditorState.create({doc:Text.of(lines),
            extensions:[ancestorHandles ? withParentHandles : yaml(), ...defaults]});
        const matches = [];
        for (let pos = 0; pos <= state.doc.length; pos++) for (const dir of [-1,1]) {
            for (const limit of [0,2]) {
                const result = matchBrackets(state, pos, dir, {maxScanDistance:limit});
                matches.push([pos,dir,limit,wrap(result)]);
            }
        }
        const quotes = [];
        for (const [at, token] of probes) {
            const pos = at(state.doc.toString());
            assert(pos >= 0 && pos <= state.doc.length);
            const cursor = state.update({selection:{anchor:pos}}).state;
            const tr = insertBracket(cursor, token);
            quotes.push([pos,units(token), tr ? [tr.state.doc.toJSON().map(units), tr.state.selection.main.head] : null]);
        }
        console.log(JSON.stringify({name,ancestorHandles,lines:lines.map(units),matches,quotes}));
    }
} finally {
    rmSync(scratch, {recursive:true, force:true});
}
