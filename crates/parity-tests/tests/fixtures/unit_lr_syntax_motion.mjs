// node unit_lr_syntax_motion.mjs <local npm archives> > unit_lr_syntax_motion.jsonl
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local npm archives');
const archives = resolve(process.argv[2]);
const scratch = mkdtempSync(join(tmpdir(), 'unit-lr-syntax-motion-'));
const units = text => Array.from({length: text.length}, (_, i) => text.charCodeAt(i));

try {
    const {pins, load} = pinnedModules(archives, scratch);
    for (const {name, version} of pins.values()) {
        const archive = join(archives, name.replace('/', '__'), `${name.split('/').at(-1)}-${version}.tgz`);
        assert(existsSync(archive), `missing offline archive: ${archive}`);
    }
    const {EditorState, EditorSelection, Text, Transaction} = await load('@codemirror/state');
    const {forceParsing, ParseContext, Language, ensureSyntaxTree} = await load('@codemirror/language');
    const {Direction} = await load('@codemirror/view');
    const {cursorSyntaxLeft, cursorSyntaxRight, selectSyntaxLeft, selectSyntaxRight} = await load('@codemirror/commands');
    const {goLanguage: go} = await load('@codemirror/lang-go');
    const {jsonLanguage: json} = await load('@codemirror/lang-json');
    const {lezerLanguage: lezer} = await load('@codemirror/lang-lezer');
    const {wastLanguage: wast} = await load('@codemirror/lang-wast');
    const {xmlLanguage: xml} = await load('@codemirror/lang-xml');
    const {yamlFrontmatter} = await load('@codemirror/lang-yaml');
    const cases = [
        ['go', go, ['package p', 'var x = f("😀)", x) // comment', 'var y = `[\ud800]`']],
        ['json', json, ['{ "a😀": [0, 1], "b": {}, "c": "[)]" }']],
        ['lezer', lezer, ['@top T { ( "😀\\\ud800" | "ab" ) }', 'Other { "b" }']],
        ['wast', wast, ['(module (; x\r\n y ;)', ' (data ")😀") (func))']],
        ['plain', [], ['a😀b']],
        ['viewport', lezer, ['@top T { "😀 text" }', 'Next { "later" }']],
        ['frontmatter-json', yamlFrontmatter({content: json}), ['---', 'values: [😀, 1]', '---', '{"a": [1, "\ud800😀"]}']],
        ['frontmatter-xml', yamlFrontmatter({content: xml}), ['---', 'note: "😀"', '---', '<top value="\ud800"><b/>😀</top>']],
        ['frontmatter-empty', yamlFrontmatter({content: xml}), ['---', '---', '']],
    ];
    Date.now = () => 0;
    for (const [name, language, lines] of cases) {
        const doc = Text.of(lines);
        const base = EditorState.create({doc, extensions: [language, EditorState.allowMultipleSelections.of(true), EditorState.lineSeparator.of('||')]});
        const view = {
            state: base,
            viewport: {from: 0, to: doc.length},
            dispatch(spec) { this.state = this.state.update(spec).state; },
        };
        let split = null;
        if (name === 'viewport') {
            const ctx = ParseContext.create(language.parser, base, {from: 0, to: 0});
            const LanguageState = base.field(Language.state).constructor;
            view.dispatch({effects: Language.setState.of(new LanguageState(ctx))});
            split = doc.toString().indexOf('😀') + 1;
        } else if (name !== 'plain') assert(forceParsing(view, doc.length));
        const capture = (selection, rtl, command) => {
            let observed = null;
            const state = view.state.update({selection}).state;
            const handled = command({state,
                textDirectionAt(pos) {
                    assert.equal(pos, state.selection.main.head);
                    return rtl ? Direction.RTL : Direction.LTR;
                },
                dispatch(tr) {
                    assert.equal(tr.docChanged, false);
                    const result = tr.newSelection;
                    observed = [result.ranges.map(r => [r.anchor, r.head, r.assoc, r.undirectional]),
                        result.mainIndex, tr.annotation(Transaction.userEvent), tr.scrollIntoView];
                },
            });
            assert.equal(handled, observed !== null);
            return observed;
        };
        const commands = [cursorSyntaxLeft, cursorSyntaxRight, selectSyntaxLeft, selectSyntaxRight];
        const observe = (ranges, main, rtl) => {
            const selection = EditorSelection.create(ranges.map(([anchor, head, undirectional]) => undirectional
                ? EditorSelection.undirectionalRange(anchor, head) : EditorSelection.range(anchor, head)), main);
            return {ranges, main, rtl, results: commands.map(command => capture(selection, rtl, command))};
        };
        const input = Array.from({length: doc.length + 1}, (_, pos) => [[[pos, pos, false]], 0, false]);
        if (doc.length > 8) {
            input.push([[[5, 1, false], [7, 8, true]], 1, false]);
            input.push([[[1, 5, false], [7, 8, true]], 0, true]);
        }
        const queries = input.map(args => observe(...args));
        let published = null;
        if (split !== null) {
            assert(ensureSyntaxTree(view.state, split));
            assert(forceParsing(view, split));
            published = input.map(args => observe(...args));
        }
        console.log(JSON.stringify({name, lines: lines.map(units), split, queries, published}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
