// node markdown_unit_python_completion.mjs <local npm archives> > markdown_unit_python_completion.jsonl
import assert from 'node:assert/strict';
import {mkdtempSync, realpathSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local SHA-512-pinned npm archives');
const root = realpathSync(mkdtempSync(join(tmpdir(), 'markdown-python-completion-')));
const units = text => text.split('').map(ch => ch.charCodeAt(0));
const lines = state => Array.from({length: state.doc.lines}, (_, i) => units(state.doc.line(i + 1).text));
const option = ({label, type, detail, apply}) => [units(label), type ?? null, detail ?? null, !!apply];
const emit = row => console.log(JSON.stringify(row));
try {
    const {load, pins, installed} = pinnedModules(resolve(process.argv[2]), root, {offline: true});
    assert.equal(pins.get('@codemirror/lang-markdown').version, '6.5.2');
    assert.equal(pins.get('@codemirror/lang-python').version, '6.2.1');
    const {markdown} = await load('@codemirror/lang-markdown');
    const {python, pythonLanguage, localCompletionSource, globalCompletion} = await load('@codemirror/lang-python');
    const {LanguageDescription, syntaxTree} = await load('@codemirror/language');
    const {Compartment, EditorState, Text, Transaction} = await load('@codemirror/state');
    const {CompletionContext, insertCompletionText, pickedCompletion} = await load('@codemirror/autocomplete');
    const full = python();
    const desc = LanguageDescription.of({name: 'python', support: full});
    const host = codeLanguages => markdown({codeLanguages, completeHTMLTags: false});
    const doc = Text.of(['# 😀\ud800 heading', '', '> ```python meta', '> import os',
        '> outside = 1', '> def greet(param):', '>     inner = 2', '>     😀local = 3',
        '>     pri', '>     inner = 4', '>     later = 5', '>     obj.name', '>     # hidden\udc00',
        '>     "text"', '>     f"{param}"', '> ```', '', 'prose word', '', 'single', '',
        '```text', 'outside', '```']);
    const text = doc.toString();
    const after = token => {
        const start = text.indexOf(token);
        assert(start >= 0, token);
        return start + token.length;
    };
    const caret = after('    pri');
    const slot = new Compartment();
    const create = (...extensions) => EditorState.create({doc, selection: {anchor: caret},
        extensions: [EditorState.lineSeparator.of('::'), ...extensions]});
    const bare = create(host([desc]), slot.of([]));
    const supported = bare.update({effects: slot.reconfigure(full.support)}).state;
    const noParser = create(host(), full.support);
    const cleared = supported.update({effects: slot.reconfigure([])}).state;
    assert.equal(syntaxTree(bare), syntaxTree(supported));
    assert.equal(syntaxTree(bare), syntaxTree(cleared));
    const callback = create(host(info => info === 'python' ? pythonLanguage : null));
    const direct = [localCompletionSource, globalCompletion];
    const sources = (state, at, side) => state.languageDataAt('autocomplete', at, side);
    const run = (source, state, at, explicit) => source(new CompletionContext(state, at, explicit));
    const catalog = run(globalCompletion, supported, caret, false).options;
    const result = (source, state, at, explicit) => {
        const found = run(source, state, at, explicit);
        if (!found) return null;
        if (source === globalCompletion) assert.equal(found.options, catalog);
        return [found.from, found.to ?? null, found.filter !== false,
            source === globalCompletion ? 'catalog' : found.options.map(option)];
    };
    const cases = [
        ['in function', caret], ['middle of variable', caret - 1], ['split pair in identifier', after('    \ud83d')],
        ['property', after('obj.na')], ['comment', after('# hidden')], ['string', after('"te')],
        ['format replacement', after('f"{par')], ['format end', after('f"{param}"')],
        ['first code start', after('meta\n> ')], ['later code start', after('\n>     inner = 2\n> ')],
        ['quote gap', after('\n>     inner = 2\n>')], ['opening info', after('meta')],
        ['closing mark', text.lastIndexOf('\n> ```') + '\n> `'.length],
        ['prose', after('prose word')], ['single word prose', after('single')], ['other fence', after('text\noutside')],
    ];
    function probe(state, name, at) {
        const registered = [-1, 1].map(side => sources(state, at, side).map(source => {
            const index = direct.indexOf(source);
            assert(index >= 0);
            return index;
        }));
        const results = [false, true].map(explicit => direct.map(source => result(source, state, at, explicit)));
        for (const explicit of [false, true]) {
            assert.deepEqual(sources(state, at, -1).map(source => result(source, state, at, explicit)),
                registered[0].map(index => results[+explicit][index]));
        }
        return {name, at, registered, results};
    }
    const probes = state => cases.map(([name, at]) => probe(state, name, at));
    const original = probes(bare);
    assert.deepEqual(probes(callback), original);
    assert.deepEqual(probes(cleared), original);
    const withSupport = probes(supported);
    assert.deepEqual(original, withSupport.map(probe => ({...probe, registered: [[], []]})));
    assert.deepEqual(sources(noParser, caret), []);
    assert.deepEqual(sources(supported, caret), direct);
    const originalOptions = run(localCompletionSource, bare, caret, false).options;
    const supportedOptions = run(localCompletionSource, supported, caret, false).options;
    assert(originalOptions.every((item, i) => item === supportedOptions[i]));
    assert.deepEqual(originalOptions.map(item => item.label), ['inner', '😀local', 'inner', 'later', 'param', 'os', 'outside', 'greet']);

    const picked = run(sources(supported, caret)[1], supported, caret, true);
    const item = picked.options.find(item => item.label === 'print');
    assert(item && !item.apply);
    const tr = supported.update({...insertCompletionText(supported, item.label, picked.from, picked.to ?? caret),
        annotations: [pickedCompletion.of(item), Transaction.userEvent.of('input.complete')]});
    const afterPick = tr.state;
    assert.notEqual(syntaxTree(afterPick), syntaxTree(supported));
    assert.deepEqual(probes(bare), original);
    assert.deepEqual(run(localCompletionSource, supported, caret, false).options, supportedOptions);

    const packages = [...installed.keys()].sort().map(name => {
        const {version, integrity} = pins.get(name);
        return [name, version, integrity];
    });
    emit({packages, lines: lines(bare), caret, catalog: catalog.map(option)});
    for (const row of withSupport) emit({mode: 'mounted', ...row});
    emit({mode: 'no parser', ...probe(noParser, 'in function', caret)});
    emit({pick: option(item), range: [picked.from, picked.to ?? caret], lines: lines(afterPick),
        selection: [afterPick.selection.main.anchor, afterPick.selection.main.head],
        flags: [tr.annotation(pickedCompletion) === item, tr.isUserEvent('input.complete'), tr.scrollIntoView],
        probe: probe(afterPick, 'after pick', afterPick.selection.main.head)});
} finally {
    rmSync(root, {recursive: true, force: true});
}
