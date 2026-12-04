// node unit_lr_parent_syntax.mjs <local-archive-root> > unit_lr_parent_syntax.jsonl
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local npm archives');
const archives = resolve(process.argv[2]);
const scratch = mkdtempSync(join(tmpdir(), 'unit-lr-parent-'));
const units = text => Array.from({length: text.length}, (_, i) => text.charCodeAt(i));

try {
    const {pins, load} = pinnedModules(archives, scratch);
    for (const {name, version} of pins.values()) {
        const file = join(archives, name.replace('/', '__'), `${name.split('/').at(-1)}-${version}.tgz`);
        assert(existsSync(file), `missing offline archive: ${file}`);
    }
    const {EditorState, EditorSelection, Text, Transaction} = await load('@codemirror/state');
    const {selectParentSyntax} = await load('@codemirror/commands');
    const {goLanguage: go} = await load('@codemirror/lang-go');
    const {lezerLanguage: lezer} = await load('@codemirror/lang-lezer');
    const {jsonLanguage: json} = await load('@codemirror/lang-json');
    const {wastLanguage: wast} = await load('@codemirror/lang-wast');
    const languages = {go, lezer, json, wast};
    for (const [name, lines, words, competing] of [
        ['go', ['// 😀\r ignored', 'func f() {', ' x := "😀\\\ud800"', '\treturn', '}'], ['func', 'return'], 'json'],
        ['lezer', ['// 😀\r ignored', "@top Main { (@digit+ | '😀\\\ud800') }"] , ['Main', '@digit'], 'go'],
        ['wast', [';; 😀\r ignored', '(module (func (export "😀\\\ud800") i32.const 0))'], ['func', 'i32.const'], 'lezer'],
        ['json', ['{', '"x": ["😀", {"y": false}]', '}'], ['"x"', 'false'], 'wast'],
    ]) {
        const doc = Text.of(lines), source = doc.toString();
        const first = source.indexOf(words[0]), second = source.indexOf(words[1]);
        assert(first >= 0 && second >= 0);
        const pair = source.lastIndexOf('😀');
        const probes = [0, first, first + 1, second - 1, second, pair + 1, pair + 2, doc.length]
            .map(at => EditorSelection.single(at));
        probes.push(EditorSelection.single(second + words[1].length, second));
        probes.push(EditorSelection.create([EditorSelection.cursor(first + 1), EditorSelection.range(second + 2, second)], 1));
        for (const selection of probes) {
            let state = EditorState.create({doc, selection, extensions: [languages[name], languages[competing], EditorState.allowMultipleSelections.of(true)]});
            const steps = [];
            for (let i = 0; i < 8; i++) {
                let tr = null;
                if (!selectParentSyntax({state, dispatch(value) { tr = value; }})) {
                    assert.equal(tr, null);
                    steps.push(null);
                    break;
                }
                assert(tr.changes.empty);
                steps.push({selection: tr.newSelection.toJSON(), directions: tr.newSelection.ranges.map(r => r.undirectional),
                    event: tr.annotation(Transaction.userEvent), scroll: tr.scrollIntoView});
                state = tr.state;
            }
            console.log(JSON.stringify({name, competing, lines: lines.map(units), selection: selection.toJSON(), steps}));
        }
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
