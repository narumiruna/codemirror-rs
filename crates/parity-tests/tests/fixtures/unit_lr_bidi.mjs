// node unit_lr_bidi.mjs <local npm archives> > unit_lr_bidi.jsonl
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local npm archives');
const archives = resolve(process.argv[2]);
const scratch = mkdtempSync(join(tmpdir(), 'unit-lr-bidi-'));
const units = text => Array.from({length: text.length}, (_, i) => text.charCodeAt(i));

try {
    const {pins, load} = pinnedModules(archives, scratch);
    for (const {name, version} of pins.values()) {
        const archive = join(archives, name.replace('/', '__'), `${name.split('/').at(-1)}-${version}.tgz`);
        assert(existsSync(archive), `missing offline archive: ${archive}`);
    }
    const {EditorState, Text} = await load('@codemirror/state');
    const {Direction, EditorView} = await load('@codemirror/view');
    const {bidiIsolates, forceParsing} = await load('@codemirror/language');
    const {NodeProp} = await load('@lezer/common');
    const {goLanguage: go} = await load('@codemirror/lang-go');
    const {jsonLanguage: json} = await load('@codemirror/lang-json');
    const {lezerLanguage: lezer} = await load('@codemirror/lang-lezer');
    const {wastLanguage: wast} = await load('@codemirror/lang-wast');
    const {sql, StandardSQL, MySQL} = await load('@codemirror/lang-sql');
    const languages = {go, json, lezer, wast};
    const long = 'a'.repeat(4098);
    const cases = [
        ['go', ['package p', 'var a = `אב😀\ud800\r which`', 'var s = `left`'], {}],
        ['lezer', ['@top Main { "אב😀" }', 'Other { "x" }'], {Body: 'rtl', Literal: 'ltr'}],
        ['wast', ['(module (; left ;)', ' (data "אב😀")', ' (; right ;) )'], {App: 'rtl', BlockComment: null}],
        ['wast', [';; אב😀', '(func)', ';; אב', '(func     )', ';; אב'], {App: 'ltr'}],
        ['json', ['["' + long + 'אב😀",', ' "only left"]'], {}],
        ['json', ['["' + long + 'אב😀",', ' "short אב"]'], {PropertyName: null}],
        ['StandardSQL', ['/* left', 'אב */ SELECT \'גד😀\ud800\', "name", B\'01\'; -- tail\rhidden'], {}],
        ['MySQL', ['SELECT `name😀`, "left", 0b01; # tail', 'SELECT 1;'], {}],
    ];
    for (const [name, lines, props] of cases) {
        const dialect = {StandardSQL, MySQL}[name];
        const language = dialect ? sql({dialect}) :
            languages[name].configure({props: [NodeProp.isolate.add(type => props[type.name])]});
        const doc = Text.of(lines);
        const pair = doc.toString().indexOf('😀');
        const endLine = doc.line(doc.lineAt(pair).number).to;
        const all = [[0, doc.length]], partial = [[pair + 1, endLine]], touch = [[endLine, endLine]];
        const probes = [];
        for (const [visible, always, rtl, perLine] of [
            [all, false, false, false], [all, true, false, false],
            [partial, false, false, false], [partial, true, false, false],
            [touch, true, false, false], [partial, false, true, false], [partial, false, false, true],
            [[[pair - 3, pair - 2]], false, false, false],
        ]) {
            const ext = bidiIsolates({alwaysIsolate: always});
            const view = {
                state: EditorState.create({doc, extensions: [language, ext, EditorView.perLineTextDirection.of(perLine)]}),
                textDirection: rtl ? Direction.RTL : Direction.LTR,
                visibleRanges: visible.map(([from, to]) => ({from, to})),
                dispatch(spec) { this.state = this.state.update(spec).state; },
            };
            assert(forceParsing(view, doc.length, 5000));
            const marks = [];
            const iter = ext[0].create(view).decorations.iter();
            for (; iter.value; iter.next()) {
                assert.equal(iter.value.spec.class, 'cm-iso');
                assert.equal(iter.value.spec.inclusive, true);
                marks.push([iter.from, iter.to, iter.value.spec.attributes.dir]);
            }
            probes.push({visible, always, rtl, perLine, marks});
        }
        console.log(JSON.stringify({name, lines: lines.map(units), props, probes}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
