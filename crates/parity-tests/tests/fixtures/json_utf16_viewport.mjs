// node crates/parity-tests/tests/fixtures/json_utf16_viewport.mjs <archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

const scratch = mkdtempSync(join(tmpdir(), 'codemirror-json-unit-viewport.'));
const units = text => Array.from({length: text.length}, (_, i) => text.charCodeAt(i));

try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {jsonLanguage} = await load('@codemirror/lang-json');
    const {EditorState, Text} = await load('@codemirror/state');
    const {selectParentSyntax} = await load('@codemirror/commands');
    const {ensureSyntaxTree, foldable, forceParsing, getIndentation, Language, ParseContext,
        syntaxTree, syntaxTreeAvailable} = await load('@codemirror/language');

    const lines = ['["😀",\r', '1,2,"old"]'];
    const doc = Text.of(lines);
    const probe = [3, 4, 8, 17];
    const rows = tree => {
        const result = [];
        tree.iterate({enter: node => result.push([node.name, node.from, node.to])});
        return result;
    };
    function initial(strict) {
        const language = strict ? jsonLanguage.configure({strict: true}) : jsonLanguage;
        const state = EditorState.create({doc, selection: {anchor: 3}, extensions: language});
        // The ordinary bootstrap finishes this short document. Seed the same
        // pinned parse context at zero to exercise publication without a clock.
        const context = ParseContext.create(language.parser, state, {from: 0, to: 0});
        assert(context.work(5000, 0));
        const LanguageState = state.field(Language.state).constructor;
        return state.update({effects: Language.setState.of(new LanguageState(context))}).state;
    }
    function snapshot(state) {
        let parent = null;
        selectParentSyntax({state, dispatch(tr) {
            const {anchor, head, assoc, undirectional} = tr.state.selection.main;
            parent = [anchor, head, assoc, undirectional, tr.isUserEvent('select'), tr.scrollIntoView];
        }});
        const line = state.doc.line(1);
        const fold = foldable(state, line.from, line.to);
        return {
            rows: rows(syntaxTree(state)), parent,
            indentation: probe.map(at => at <= state.doc.length ? getIndentation(state, at) : null),
            fold: fold ? [fold.from, fold.to] : null,
        };
    }
    function viewFor(state) {
        return {state, viewport: {from: 0, to: state.doc.length}, dispatch(spec) {
            this.state = this.state.update(spec).state;
        }};
    }
    function trace(strict) {
        const view = viewFor(initial(strict));
        const retained = view.state;
        const original = snapshot(retained);
        const ready = ensureSyntaxTree(view.state, 3, 5000);
        assert(ready);
        const stage = {
            rows: rows(ready), unchanged: JSON.stringify(snapshot(view.state)) === JSON.stringify(original),
            available: [3, 4].map(at => syntaxTreeAvailable(view.state, at)),
        };
        const selection = view.state.update({selection: {anchor: 3}}).state;
        assert(syntaxTree(selection) === ready);
        assert(forceParsing(view, 3, 5000));
        const prefix = snapshot(view.state);
        assert(syntaxTree(view.state) === ready);
        assert(forceParsing(view, 17, 5000));
        const beforeEof = {state: snapshot(view.state), complete: syntaxTreeAvailable(view.state)};
        assert(forceParsing(view, doc.length, 5000));
        const end = {state: snapshot(view.state), complete: syntaxTreeAvailable(view.state)};
        assert.deepEqual(snapshot(retained), original);
        console.log(JSON.stringify({kind: 'publish', strict, lines: lines.map(units), probe,
            original, stage, prefix, beforeEof, end}));
    }
    trace(false);
    trace(true);

    for (const {name, changes} of [
        {name: 'unread tail', changes: {from: 13, to: 16, insert: '\udc00'}},
        {name: 'observed low surrogate', changes: {from: 3, to: 4}},
    ]) {
        const view = viewFor(initial(false));
        assert(forceParsing(view, 3, 5000));
        const retained = view.state;
        const old = snapshot(retained);
        view.dispatch({changes});
        assert(forceParsing(view, view.state.doc.length, 5000));
        assert.deepEqual(snapshot(retained), old);
        console.log(JSON.stringify({kind: 'edit', name, lines: lines.map(units),
            change: [changes.from, changes.to, units(changes.insert ?? '')], probe, old,
            after: snapshot(view.state)}));
    }

    const view = viewFor(initial(true));
    assert(forceParsing(view, 3, 5000));
    // The pin throws during the synchronous state update. The native viewport
    // reports the same absolute error on an explicit work call instead.
    assert(forceParsing(view, doc.length, 5000));
    let offset;
    try {
        view.dispatch({changes: {from: 17, to: 18}});
    } catch (error) {
        assert(error instanceof SyntaxError);
        offset = +/ at (\d+)$/.exec(error.message)[1];
    }
    assert.equal(offset, 17);
    console.log(JSON.stringify({kind: 'strict edit', lines: lines.map(units), offset}));
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
