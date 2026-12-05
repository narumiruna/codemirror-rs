// node unit_strict_language_switch.mjs <local npm archives>
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local npm archives');
const archives = resolve(process.argv[2]);
const scratch = mkdtempSync(join(tmpdir(), 'unit-strict-switch-'));
const units = text => Array.from({length: text.length}, (_, i) => text.charCodeAt(i));
const now = Date.now;
try {
    const {pins, load} = pinnedModules(archives, scratch);
    for (const {name, version} of pins.values()) {
        const file = join(archives, name.replace('/', '__'), `${name.split('/').at(-1)}-${version}.tgz`);
        assert(existsSync(file), `missing offline archive: ${file}`);
    }
    const {Compartment, EditorState, Text} = await load('@codemirror/state');
    const {language, syntaxTree} = await load('@codemirror/language');
    const {yamlFrontmatter} = await load('@codemirror/lang-yaml');
    const parsers = {};
    for (const name of ['json', 'lezer', 'go', 'wast', 'xml', 'yaml']) {
        const mod = await load('@codemirror/lang-' + name);
        parsers[name] = mod[name + 'Language'].configure({strict: true});
    }
    parsers.frontmatter = yamlFrontmatter({content: parsers.xml}).language;
    parsers.bare = [];
    Date.now = () => 1;
    function run(from, to, lines, replacement, preinstalled, readResult) {
        const slot = new Compartment();
        const extensions = [slot.of(preinstalled ? [parsers[from], parsers[to]] : parsers[from])];
        if (readResult) extensions.push(EditorState.transactionFilter.of(tr => {
            void tr.state;
            return tr;
        }));
        const start = EditorState.create({doc: Text.of(lines), extensions});
        const retained = syntaxTree(start);
        let phase = 'prepare', expected;
        try {
            const tr = start.update({changes: {from: 0, to: start.doc.length, insert: Text.of(replacement)},
                effects: slot.reconfigure(parsers[to])});
            phase = 'result';
            const result = tr.state;
            assert.equal(result.facet(language), parsers[to]);
            assert.deepEqual(result.doc.toJSON(), replacement);
            expected = {root: syntaxTree(result).topNode.name};
        } catch (error) {
            const match = /^No parse at (\d+)$/.exec(error.message);
            if (!match || !(error instanceof SyntaxError)) throw error;
            expected = {phase, offset: Number(match[1])};
        }
        assert.deepEqual(start.doc.toJSON(), lines);
        assert.equal(syntaxTree(start), retained);
        console.log(JSON.stringify({from, to, lines: lines.map(units), replacement: replacement.map(units),
            preinstalled, readResult, expected}));
        return expected;
    }
    for (const [from, to, before, valid, invalid] of [
        ['json', 'go', ['[]'], ['package p', 'var v = "😀"'], ['package p', 'var v = @']],
        ['json', 'lezer', ['[]'], ['@top T { "😀" }'], ['@top T { "😀" =']],
        ['json', 'wast', ['[]'], ['(module (func (export "😀")))'], ['(module (func (export "😀"))']],
        ['json', 'xml', ['"<"'], ['<a/>'], ['<a>&broken']],
        ['lezer', 'yaml', ['@top T { "a" }'], ['title: "😀"', 'rest: [1, 2]'], ['x: [1, 2']],
        ['json', 'frontmatter', ['"<"'], ['---', 'title: "😀"', '---', '<a/>'], ['---', 'title: "😀"', '---', '<a>&broken']],
    ]) {
        assert('root' in run(from, to, before, valid, false, false));
        assert('root' in run(from, to, before, valid, true, true));
        assert.equal(run(from, to, before, invalid, false, false).phase, 'result');
        assert.equal(run(from, to, before, invalid, false, true).phase, 'prepare');
        assert.equal(run('bare', to, before, valid, false, false).phase, 'result');
    }
} finally {
    Date.now = now;
    rmSync(scratch, {recursive: true, force: true});
}
