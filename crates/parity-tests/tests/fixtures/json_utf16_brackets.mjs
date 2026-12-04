// node crates/parity-tests/tests/fixtures/json_utf16_brackets.mjs <archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

const units = text => Array.from({length: text.length}, (_, i) => text.charCodeAt(i));
const cases = [
    {name: 'stored breaks and both bracket directions', lines: ['{', '"😀": [', '"\ud800", {}', ']', '}']},
    {name: 'wrong and absent closers', lines: ['{"a": [1}', '"b": [2,']},
    {name: 'plain pairs are filtered by grammar type', lines: ['["(\ud800", "\udc00)", {"x": "()"}]']},
    {name: 'a pair can end between surrogate units', lines: ['["😀", "\ud800x\udc00"]'], brackets: '\ud83d\ude00\ud800\udc00'},
    {name: 'plain scan stops at a chunk boundary', lines: ['["(\ud800",', '"😀)", "()"]'], distance: 3},
    {name: 'custom marked punctuation roles', lines: ['{"x": 1, "y": 2}'], brackets: ':,'},
    {name: 'missing marked mate handle', lines: ['[12, 34, 56]'], mode: 'number'},
    {name: 'marked ancestor returns a child handle', lines: ['[[12], [34], [56]]'], mode: 'array'},
    {name: 'no attachment means plain matching', lines: ['["\ud800{"]', '"}"'], mode: 'plain'},
];
const scratch = mkdtempSync(join(tmpdir(), 'codemirror-json-unit-brackets.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {json, jsonLanguage} = await load('@codemirror/lang-json');
    const {EditorState, Text} = await load('@codemirror/state');
    const {bracketMatchingHandle, forceParsing, matchBrackets} = await load('@codemirror/language');
    const {NodeProp} = await load('@lezer/common');
    const {cursorMatchingBracket, selectMatchingBracket} = await load('@codemirror/commands');
    for (const {name, lines, brackets, distance, mode} of cases) {
        const mark = mode == 'number' ? 'Number' : mode == 'array' ? 'Array' : null;
        const extension = mode == 'plain' ? [] : !mark ? json() : jsonLanguage.configure({props: [
            NodeProp.closedBy.add(type => type.name == mark ? [mark] : undefined),
            NodeProp.openedBy.add(type => type.name == mark ? [mark] : undefined),
            bracketMatchingHandle.add(type => type.name != mark ? undefined : mode == 'array'
                ? node => node.getChild('Number')
                : node => node.from == 5 ? null : node),
        ]});
        const view = {state: EditorState.create({doc: Text.of(lines), extensions: extension}),
            dispatch(spec) { this.state = this.state.update(spec).state; }};
        if (mode != 'plain') assert(forceParsing(view, view.state.doc.length, 5000));
        const config = {brackets, maxScanDistance: distance};
        const queries = Array.from({length: view.state.doc.length + 1}, (_, at) => [1, -1].map(dir => {
            const found = matchBrackets(view.state, at, dir, config);
            const span = range => range ? [range.from, range.to] : null;
            return found ? [span(found.start), span(found.end), found.matched] : null;
        }));
        const commands = Array.from({length: view.state.doc.length + 1}, (_, at) => {
            const state = view.state.update({selection: {anchor: 0, head: at}}).state;
            return [cursorMatchingBracket, selectMatchingBracket].map(command => {
                let result = null;
                const handled = command({state, dispatch(tr) {
                    const range = tr.newSelection.main;
                    result = [range.anchor, range.head, tr.scrollIntoView, tr.docChanged];
                }});
                assert.equal(handled, result != null);
                return result;
            });
        });
        console.log(JSON.stringify({name, lines: lines.map(units), brackets: brackets && units(brackets), distance, mode, queries, commands}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
