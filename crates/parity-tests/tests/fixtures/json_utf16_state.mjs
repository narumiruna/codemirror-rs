// node crates/parity-tests/tests/fixtures/json_utf16_state.mjs <archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

const scratch = mkdtempSync(join(tmpdir(), 'codemirror-json-unit-state.'));
const units = text => Array.from({length: text.length}, (_, i) => text.charCodeAt(i));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {json, jsonLanguage} = await load('@codemirror/lang-json');
    const {Compartment, EditorState, Prec, Text} = await load('@codemirror/state');
    const {IndentContext, defineLanguageFacet, foldInside, foldNodeProp, foldService, foldable,
        forceParsing, getIndentation, indentNodeProp, indentUnit, language, languageDataProp, syntaxTree} = await load('@codemirror/language');
    const {closeBrackets, insertBracket} = await load('@codemirror/autocomplete');
    const {selectParentSyntax} = await load('@codemirror/commands');
    const {highlightTree, tags} = await load('@lezer/highlight');
    const tagNames = new Map(Object.entries(tags).filter(([, tag]) => typeof tag !== 'function').map(([name, tag]) => [tag, name]));
    const highlighter = {style: input => input.map(tag => { assert(tagNames.has(tag)); return tagNames.get(tag); }).join(' ')};
    const slot = new Compartment();
    const facet = defineLanguageFacet({probe: 'alternate'});
    const alternate = jsonLanguage.configure({props: [
        languageDataProp.add(type => type.isTop ? facet : undefined),
    ]}, 'alternate JSON');
    const strict = jsonLanguage.configure({strict: true}, 'strict JSON');
    const folding = jsonLanguage.configure({props: [foldNodeProp.add(type => {
        if (type.name == 'Array') return null;
        if (type.name == 'Object') return (node, state) => {
            const span = foldInside(node);
            return span && {from: span.from, to: span.to - Number(state.doc.sliceString(6, 7).charCodeAt(0) == 0xd83d)};
        };
    }), indentNodeProp.add(type => {
        if (type.name == 'Array') return null;
        if (type.name == 'Object') return cx => cx.continue() + cx.baseIndent + cx.pos % 3;
    })]}, 'configured JSON');
    const fallback = foldService.of((_, from, to) => from == 4 ? {from: from + 4, to: to + 3} : null);
    const preferred = Prec.high(foldService.of((_, from, to) => from == 4 ? {from: from + 3, to: to + 2} : null));
    const lines = ['  {', '\t"😀": [ "lead",', '    "\ud800",', '    {"value": "\udc00"}', '  ]', '  }'];
    const settings = [EditorState.tabSize.of(4), indentUnit.of('  '), closeBrackets()];
    function complete(state) {
        if (!state.facet(language)) return state;
        const view = {state, dispatch(spec) { this.state = this.state.update(spec).state; }};
        assert(forceParsing(view, state.doc.length, 5000));
        return view.state;
    }
    let state = complete(EditorState.create({doc: Text.of(lines), extensions: [settings,
        slot.of(json()), jsonLanguage.data.of({probe: 'stock entry'})]}));
    const points = state => Array.from({length: state.doc.length + 1}, (_, at) => at);
    function snapshot(name, next) {
        next = complete(next);
        const tree = syntaxTree(next), treeRows = [];
        tree.iterate({enter: node => treeRows.push([node.name, node.from, node.to])});
        const folds = Array.from({length: next.doc.lines}, (_, i) => {
            const line = next.doc.line(i + 1);
            const span = foldable(next, line.from, line.to);
            return span ? [span.from, span.to] : null;
        });
        const plain = new IndentContext(next);
        const simulated = new IndentContext(next, {simulateBreak: 7, simulateDoubleBreak: true,
            overrideIndentation: start => start == 0 ? 6 : -1});
        const indentation = points(next).map(at => [getIndentation(plain, at), getIndentation(simulated, at)]);
        const data = ['closeBrackets', 'indentOnInput', 'probe'].map(key => {
            return next.languageDataAt(key, Math.min(6, next.doc.length)).map(value => value instanceof RegExp
                ? ['}', '\u00a0]', '\u0085]', ' ]\n', '😀]'].map(text => value.test(text))
                : key === 'closeBrackets' ? value.brackets.map(units) : value);
        });
        const quotes = [], parents = [];
        for (const at of points(next)) {
            const caret = next.update({selection: {anchor: at}}).state;
            const tr = insertBracket(caret, '"');
            quotes.push(tr ? [tr.changes.toJSON(), tr.selection.main.head] : null);
            let parent = null;
            selectParentSyntax({state: caret, dispatch: tr => {
                const range = tr.newSelection.main;
                parent = [range.anchor, range.head, range.undirectional, tr.scrollIntoView];
            }});
            parents.push(parent);
        }
        const clip = Math.min(7, next.doc.length);
        const highlights = [];
        highlightTree(tree, highlighter, (from, to, classes) => highlights.push([from, to, classes.split(' ')]), clip);

        console.log(JSON.stringify({name, active: next.facet(language)?.name ?? null,
            same: syntaxTree(state) === tree, text: next.doc.toJSON().map(units), treeRows, folds, indentation, data, quotes, parents, highlights, clip}));
        state = next;
    }
    snapshot('create', state);
    snapshot('selection', state.update({selection: {anchor: 6}}).state);
    snapshot('configured folds', state.update({effects: slot.reconfigure(folding)}).state);
    snapshot('fold service precedence', state.update({effects: slot.reconfigure([folding, fallback, preferred])}).state);
    snapshot('stock folds restored', state.update({effects: slot.reconfigure(json())}).state);
    // Change the low unit of an emoji to make a lone lead inside the key.
    snapshot('split pair', state.update({changes: {from: 7, to: 8, insert: 'x'}}).state);
    snapshot('alternate', state.update({effects: slot.reconfigure([alternate, json()])}).state);
    snapshot('same handle', state.update({effects: slot.reconfigure([alternate, alternate])}).state);
    const repaired = Text.of(state.doc.toJSON().map(text => text.toWellFormed()));
    snapshot('strict repair', state.update({effects: slot.reconfigure(strict),
        changes: {from: 0, to: state.doc.length, insert: repaired}}).state);
    let rejected;
    try {
        complete(state.update({changes: {from: state.doc.length - 1, to: state.doc.length}}).state);
    } catch (error) {
        assert(error instanceof SyntaxError);
        rejected = +/ at (\d+)$/.exec(error.message)[1];
    }
    console.log(JSON.stringify({name: 'strict rejects', offset: rejected}));
    snapshot('unfinished', state.update({effects: slot.reconfigure(json()),
        changes: {from: state.doc.length - 1, to: state.doc.length}}).state);
    snapshot('detach', state.update({effects: slot.reconfigure([])}).state);
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
