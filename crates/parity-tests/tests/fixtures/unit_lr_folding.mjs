// node unit_lr_folding.mjs <local-archive-root> > unit_lr_folding.jsonl
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local npm archives');
const archives = resolve(process.argv[2]);
const scratch = mkdtempSync(join(tmpdir(), 'unit-lr-folding-'));
const units = text => text.split('').map(ch => ch.charCodeAt(0));
try {
    const {pins, load} = pinnedModules(archives, scratch);
    for (const {name, version} of pins.values()) {
        const file = join(archives, name.replace('/', '__'), `${name.split('/').at(-1)}-${version}.tgz`);
        assert(existsSync(file), `missing offline archive: ${file}`);
    }
    const {Compartment, EditorState, Text} = await load('@codemirror/state');
    const {foldable, foldInside, foldNodeProp, forceParsing, syntaxTree} = await load('@codemirror/language');
    const {goLanguage: Go} = await load('@codemirror/lang-go');
    const {lezerLanguage: Lezer} = await load('@codemirror/lang-lezer');
    const {wastLanguage: Wast} = await load('@codemirror/lang-wast');
    function complete(state) {
        const view = {state, dispatch(spec) { this.state = this.state.update(spec).state; }};
        assert(forceParsing(view, view.state.doc.length, 5000));
        assert.equal(syntaxTree(view.state).length, view.state.doc.length);
        return view.state;
    }
    const fold = (state, [from, to]) => {
        const span = foldable(state, from, to);
        return span ? [span.from, span.to] : null;
    };
    for (const [language, name, lines, nestedRule] of [
        ['Go', 'nested blocks', ['func f() { if true { /* 😀\r', '  🦀 */', '}\r', '}'], 'Block'],
        ['Go', 'unfinished block', ['func f() {', '  // \ud800😀', '  f()']],
        ['Go', 'closed comment with content CRLF', ['/* 😀\r', '  🦀\r\n\ud800 */']],
        ['Go', 'unfinished comment cuts pair', ['/*\r', '  猫😀x']],
        ['Go', 'unfinished comment cuts CRLF content suffix', ['/*', '  猫\r\nx']],
        ['Go', 'unfinished comment cuts between CR and stored break', ['/*', '  猫\r', 'x']],
        ['Go', 'other delimited nodes', ['import (', ' "x"', ')', 'type T interface {', ' f()', '}',
            'type S struct {', ' A int', '}', 'var v = []int{', ' 1,', '}', 'func f() {',
            ' switch v {', ' default:', ' }', ' select {', ' default:', ' }', '}']],
        ['Lezer', 'nested bodies', ['@top Main { Inner { "😀"\r', '  "🦀"', '} "b"\r', '}'], 'Body'],
        ['Lezer', 'unfinished body', ['@top Main {', "  '\\\uD800'", '']],
        ['Lezer', 'other delimited bodies', ['@tokens { Word {', ' "x"', '}\r', '}',
            '@skip {', ' Word', '}', '@precedence {', ' high @left', '}']],
        ['Wast', 'nested apps', ['(module (func "😀"\r', '  "🦀"', ') i32\r', ')'], 'App'],
        ['Wast', 'closed comment with content CRLF', ['(; 😀\r', '  🦀\r\n tail ;)']],
        ['Wast', 'unfinished app', ['(func', '  "😀\\\ud800"']],
    ]) {
        const stock = {Go, Lezer, Wast}[language];
        const slot = new Compartment();
        const current = complete(EditorState.create({doc: Text.of(lines), extensions: slot.of(stock)}));
        const queries = lines.map((_, i) => {
            const line = current.doc.line(i + 1);
            return [line.from, line.to];
        });
        if (nestedRule) {
            const from = lines[0].indexOf(language === 'Wast' ? '(' : '{') + 1;
            const to = lines[0].indexOf('😀') + 1;
            queries.push([0, to], [from, to], [from, lines[0].length]);
        }
        const result = {language, name, lines: lines.map(units), queries, stock: queries.map(q => fold(current, q))};
        if (name === 'unfinished block' || name === 'unfinished body' || name === 'unfinished app') {
            syntaxTree(current).iterate({enter(ref) {
                if (!['Block', 'Body', 'App'].includes(ref.name)) return;
                const last = ref.node.lastChild;
                assert(last.type.isError && last.to === ref.to);
                result.unfinished = [ref.name, ref.type.id, ref.from, ref.to, last.from, last.to];
            }});
            assert(result.unfinished);
            const closer = language === 'Wast' ? ')' : '}';
            const repaired = complete(current.update({changes: {from: current.doc.length, insert: Text.of(['', closer])}}).state);
            result.closer = closer;
            result.repaired = fold(repaired, queries[0]);
            assert.deepEqual(queries.map(q => fold(current, q)), result.stock);
        }
        if (nestedRule) {
            const base = stock.configure({props: [foldNodeProp.add(type => type.name === nestedRule
                ? () => assert.fail('overridden fold rule ran') : undefined)]});
            const replacements = base.configure({props: [foldNodeProp.add(type => type.name === nestedRule
                ? (node, state) => {
                    const inside = foldInside(node);
                    const at = state.doc.toString().indexOf('🦀') + 1;
                    return inside && {from: inside.from, to: at};
                } : undefined)]});
            const unset = base.configure({props: [foldNodeProp.add(type => type.name === nestedRule
                ? null : undefined)]});
            const configure = (state, extension) => complete(state.update({effects: slot.reconfigure(extension)}).state);
            const configured = configure(current, replacements);
            result.configured = queries.map(q => fold(configured, q));
            const removed = configure(configured, unset);
            result.removed = queries.map(q => fold(removed, q));
            assert.deepEqual(queries.map(q => fold(configured, q)), result.configured);
            assert.deepEqual(queries.map(q => fold(current, q)), result.stock);
        }
        console.log(JSON.stringify(result));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
