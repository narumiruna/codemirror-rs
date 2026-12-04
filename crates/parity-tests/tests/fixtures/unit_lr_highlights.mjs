// node unit_lr_highlights.mjs <local npm archives> > unit_lr_highlights.jsonl
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local npm archives');
const archives = resolve(process.argv[2]);
const scratch = mkdtempSync(join(tmpdir(), 'unit-lr-highlights-'));
const units = text => Array.from({length: text.length}, (_, i) => text.charCodeAt(i));

try {
    const {pins, load} = pinnedModules(archives, scratch);
    for (const {name, version} of pins.values()) {
        const archive = join(archives, name.replace('/', '__'), `${name.split('/').at(-1)}-${version}.tgz`);
        assert(existsSync(archive), `missing offline archive: ${archive}`);
    }
    const {EditorState, Text} = await load('@codemirror/state');
    const {ensureSyntaxTree, forceParsing, Language, ParseContext, syntaxTree} = await load('@codemirror/language');
    const {highlightTree, styleTags, tags} = await load('@lezer/highlight');
    const {goLanguage} = await load('@codemirror/lang-go');
    const {jsonLanguage} = await load('@codemirror/lang-json');
    const {lezerLanguage} = await load('@codemirror/lang-lezer');
    const {wastLanguage} = await load('@codemirror/lang-wast');
    const names = new Map(Object.entries(tags).map(([name, tag]) => [tag, name]));
    names.set(tags.definition(tags.variableName), 'definition(variableName)');
    const encodeTags = list => list.map(tag => {
        const name = names.get(tag);
        assert(name, `unknown tag ${tag}`);
        return name;
    }).join(' ');
    const spans = (tree, from, to) => {
        const rows = [];
        highlightTree(tree, {style: list => encodeTags(list) || null}, (start, end, cls) => {
            const last = rows.at(-1);
            if (last && last[1] === start && last[2] === cls) last[1] = end;
            else rows.push([start, end, cls]);
        }, from, to);
        return rows;
    };
    for (const [name, stock, lines, rules] of [
        ['go', goLanguage, ['package p', 'var x = `😀\ud800\r raw`', 'var next = 123'], {
            'SourceFile/...': ['meta'], 'VarSpec/DefName': ['labelName'], 'RawString!': ['string'],
        }],
        ['json', jsonLanguage, ['{', ' "名😀": [0, true],', ' "next": null', '}'], {
            'JsonText/...': ['meta'], 'Property/PropertyName': ['labelName'], 'Array!': ['comment'],
        }],
        ['lezer', lezerLanguage, ['@top Main { "😀\\\ud800" }', 'Other { "next" }'], {
            'Grammar/...': ['meta'], 'RuleDeclaration/RuleName': ['labelName'], 'Body/Literal!': [],
        }],
        ['wast', wastLanguage, ['(module (; 😀\r\n comment ;)', ' (data "😀\ud800") (func))'], {
            'Module/...': ['meta'], 'App/Keyword': ['labelName'], 'String!': [],
        }],
    ]) {
        for (const configured of [false, true]) {
            const language = configured ? stock.configure({props: [styleTags(Object.fromEntries(
                Object.entries(rules).map(([selector, ls]) => [selector, ls.map(tag => tags[tag])])
            ))]}) : stock;
            const doc = Text.of(lines);
            const pair = doc.toString().indexOf('😀');
            assert(pair > 0);
            const view = {
                state: EditorState.create({doc, extensions: language}),
                dispatch(spec) { this.state = this.state.update(spec).state; },
            };
            assert(forceParsing(view, doc.length, 5000));
            const clips = [[0, doc.length], [pair + 1, pair + 2], [pair + 1, pair + 1]];
            const capture = () => clips.map(([from, to]) => spans(syntaxTree(view.state), from, to));
            const initial = capture();
            assert(initial[0].length);
            const edit = [pair, pair + 1, units('X')];
            view.dispatch({changes: {from: edit[0], to: edit[1], insert: 'X'}});
            assert(forceParsing(view, doc.length, 5000));
            console.log(JSON.stringify({name, configured, lines: lines.map(units), rules, clips,
                initial, edit, edited: capture()}));
        }
    }
    const lines = ['@top Main { "😀 abc" }', 'Tail { "longer" }'];
    const doc = Text.of(lines);
    const split = doc.toString().indexOf('😀') + 1;
    Date.now = () => 0;
    const state = EditorState.create({doc, extensions: lezerLanguage});
    const ctx = ParseContext.create(lezerLanguage.parser, state, {from: 0, to: 0});
    const LanguageState = state.field(Language.state).constructor;
    const view = {
        state: state.update({effects: Language.setState.of(new LanguageState(ctx))}).state,
        viewport: {from: 0, to: doc.length},
        dispatch(spec) { this.state = this.state.update(spec).state; },
    };
    const paint = () => spans(syntaxTree(view.state), 0, doc.length);
    assert.deepEqual(paint(), []);
    assert(ensureSyntaxTree(view.state, split));
    assert.deepEqual(paint(), []);
    assert(forceParsing(view, split));
    const treeEnd = syntaxTree(view.state).length;
    assert(treeEnd > split && treeEnd < doc.length);
    const partial = paint();
    assert(partial.some(([from, to, tag]) => from < split && to > split && tag === 'string'));
    assert(forceParsing(view, doc.length));
    console.log(JSON.stringify({name: 'viewport', lines: lines.map(units), split, treeEnd, partial, full: paint()}));
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
