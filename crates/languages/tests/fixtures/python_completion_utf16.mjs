// node python_completion_utf16.mjs <local npm archives> > python_completion_utf16.jsonl
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local SHA-512-pinned npm archives');
const archives = resolve(process.argv[2]);
const scratch = mkdtempSync(join(tmpdir(), 'python-completion-utf16-'));
const emit = row => console.log(JSON.stringify(row));
const units = text => text.split('').map(ch => ch.charCodeAt(0));
try {
    const {load, pins} = pinnedModules(archives, scratch);
    // Block the shared loader's download fallback.
    for (const {name, version} of pins.values()) {
        assert(existsSync(join(archives, name.replace('/', '__'), `${name.split('/').at(-1)}-${version}.tgz`)), name);
    }
    assert.equal(pins.get('@codemirror/lang-python').version, '6.2.1');
    assert.equal(pins.get('@lezer/python').version, '1.1.20');
    const {Compartment, EditorState, Prec, Text, Transaction} = await load('@codemirror/state');
    const {forceParsing, indentUnit, language, languageDataProp, syntaxTree} = await load('@codemirror/language');
    const {CompletionContext, insertCompletionText, nextSnippetField, pickedCompletion} = await load('@codemirror/autocomplete');
    const {globalCompletion, localCompletionSource, python, pythonLanguage} = await load('@codemirror/lang-python');
    const {jsonLanguage} = await load('@codemirror/lang-json');
    const full = python();
    const direct = [localCompletionSource, globalCompletion];
    const run = (source, state, at, explicit) => source(new CompletionContext(state, at, explicit));
    const data = (state, at) => state.languageDataAt('autocomplete', at);
    const option = ({label, type, detail, apply}) => [units(label), units(type), detail ? units(detail) : null, !!apply];
    function complete(state) {
        if (!state.facet(language)) return state;
        const view = {state, dispatch(spec) { this.state = this.state.update(spec).state; }};
        assert(forceParsing(view, state.doc.length, 5000));
        return view.state;
    }
    function create(lines, at, extensions = full, separator = '\n', end = at) {
        return complete(EditorState.create({doc: Text.of(lines), selection: {anchor: at, head: end},
            extensions: [EditorState.lineSeparator.of(separator), indentUnit.of('   '), extensions]}));
    }
    function marked(markup) {
        const at = markup.indexOf('¦');
        assert(at >= 0 && at === markup.lastIndexOf('¦'));
        return [markup.replace('¦', '').split('\n'), at];
    }
    const catalog = run(globalCompletion, create([''], 0), 0, true).options;
    emit({kind: 'catalog', options: catalog.map(option)});
    const samples = [[''], ['abc_19'], ['19'], ['a b'], ['$'], ['a$', 'b'], ['é'], ['\u00a0'], ['\u00a1'],
        ['\ufeff'], ['\u2028'], ['\uffff'], ['\x85'], ['😀'], ['\ud800'], ['\udc00'], ['a\n'],
        ['a', 'b'], ['a\u0000'], ['a', '']];
    emit({kind: 'samples', lines: samples.map(lines => lines.map(units))});
    function result(source, state, at, explicit, separator) {
        const got = run(source, state, at, explicit);
        if (got === null) return null;
        if (source === globalCompletion) assert.equal(got.options, catalog);
        const valid = new RegExp(got.validFor.source.startsWith('^') ? got.validFor.source : `^(?:${got.validFor.source})`, got.validFor.flags);
        return {from: got.from, to: got.to ?? null, filter: got.filter !== false,
            options: source === globalCompletion ? 'catalog' : got.options.map(option),
            valid: samples.map(lines => valid.test(lines.join(separator)))};
    }
    function query(name, lines, at, separator = '\n') {
        const state = create(lines, at, full, separator);
        assert.deepEqual(data(state, at), direct);
        const node = syntaxTree(state).resolveInner(at, -1);
        emit({kind: 'query', name, lines: lines.map(units), at, separator: units(separator),
            path: (() => { const path = []; for (let n = node; n; n = n.parent) path.push(n.name); return path; })(),
            results: [false, true].map(explicit => direct.map(source => result(source, state, at, explicit, separator)))});
    }
    for (const [name, markup] of [
        ['empty document', '¦'],
        ['start of word', '¦word'], ['middle of word', 'wo¦rd'], ['after word before space', 'word¦ '],
        ['after space', 'word ¦'], ['keyword', 'return¦ result'], ['short number', '123¦'],
        ['non-variable node of length 19', `${'1'.repeat(19)}¦`],
        ['non-variable node of length 20', `${'1'.repeat(20)}¦`],
        ['prefix at unit window', `é${'x'.repeat(250)}¦`],
        ['long variable and clipped global prefix', `a${'x'.repeat(251)}¦`],
        ['ASCII suffix after non-ASCII', '# 😀\uD800\uDC01\uD800\nx = cafépri¦nt'],
        ['only non-ASCII before caret', 'café¦'],
        ['inside a surrogate pair', '😀local = 2\n\ud83d¦\ude00lo'],
        ['lone high in source', 'before = 1\n\ud800¦\nafter = 2\n'],
        ['lone low in source', 'before = 1\n\udc00¦\nafter = 2\n'],
        ['comment shields', 'outer = 1\n# comme¦nt\ud800'],
        ['left boundary of a comment', 'outer = 1\n¦# comment'],
        ['string shields', "outer = 1\nx = 's\\\ud83d¦\ude00tr'"],
        ['left boundary of string', 'x = ¦"word"'],
        ['right boundary of string', 'x = "word"¦'],
        ['format literal shields', 'x = f"literal¦ {name}"'],
        ['format replacement only shields global', 'name = 1\nx = f"literal {na¦me!r}"'],
        ['nested format replacement', 'width = 3\nx = f"{name:>{wi¦dth}}"'],
        ['property shields', 'x = obj.pro¦p'],
        ['missing property', 'x = obj.¦\nafter = 1'],
        ['missing assignment value', 'before = 1\nx =¦\nafter = 2\n'],
        ['import forms and assignments', 'import os, pkg.sub as alias\nfrom lib import (b, c as alias, d)\nx, y = 1, 2\nz: T = 3\na = b = 4\nx += 1\nq¦\nx = 3'],
        ['function, class and later siblings', 'outer = 1\nclass Cls:\n  member = 2\n  def method(self, a, /, b=seed, *rest, kw=1, **opts):\n    inside = 3\n    def nested(arg):\n      hidden = 5\n    q¦\n    inside = 4\n    later = 5\n  other = 6\nlast = 7'],
        ['lambda parameters', 'outer = 1\nf = lambda a, *rest, **opts: q¦\nlast = 2'],
        ['loop body', 'outer = 1\nfor item, index in things:\n  before = 2\n  q¦\n  after = 3\nelse:\n  alternative = 4\nlast = 2'],
        ['for else body', 'outer = 1\nfor item in things:\n  before = 2\nelse:\n  alternative = 4\n  q¦\nlast = 2'],
        ['outside loop', 'for item in things:\n  inside = 1\nq¦'],
        ['match case as pattern', 'match subject:\n  case (one, two) as pair:\n    before = 1\n    q¦\n    after = 1\n  case other:\n    hidden = 2\nlast = 2'],
        ['match captures in a guard', 'match subject:\n  case (left, right) if q¦:\n    later = 1\nlast = 2'],
        ['comprehension is not a scope', 'first = 1\nxs = [i for i in q¦uery]\nlast = 2'],
        ['comment unit labels and CRLF normalization not used by stored Text', '# content\r\udc00\nx = nam¦e'],
    ]) query(name, ...marked(markup));
    query('kept content LF at end of a stored line', ['# content\ud800', 'word\n'], '# content\ud800\nword\n'.length, '::');
    query('custom separator renders the whole non-variable node', ['x', 'y'], 0, '\ud800');

    const custom = () => null;
    const customData = pythonLanguage.data.of({autocomplete: custom});
    const support = full.support;
    const configured = pythonLanguage.configure({strict: true}, 'configured Python');
    const withoutData = configured.configure({props: [languageDataProp.add(type => type.isTop ? null : undefined)]});
    const names = new Map([[localCompletionSource, 'local'], [globalCompletion, 'global'], [custom, 'custom']]);
    const route = state => data(state, state.selection.main.head).map(source => {
        assert(names.has(source));
        return names.get(source);
    });
    for (const [name, extensions] of [
        ['bare', []], ['parser only', pythonLanguage], ['support only', support], ['full', full],
        ['repeated same bundle', [full, full]], ['fresh bundles', [full, python()]],
        ['precedence', [Prec.low(python().support), full, Prec.high(customData)]],
        ['JSON wins', [full, Prec.high(jsonLanguage)]], ['Python wins', [Prec.high(full), jsonLanguage]],
        ['configured parser', [configured, support]], ['no Python data facet', [withoutData, support]],
    ]) {
        const state = create(['123'], 3, extensions);
        emit({kind: 'route', name, sources: route(state), root: state.facet(language) ? syntaxTree(state).topNode.name : null,
            direct: direct.map(source => result(source, state, 3, true, '\n'))});
    }
    const slot = new Compartment();
    const lifecycle = [];
    const [editLines, editAt] = marked('root = 1\ndef f(arg):\n  😀old = 2\n  q¦');
    const start = create(editLines, editAt, slot.of(pythonLanguage));
    const attach = complete(start.update({effects: slot.reconfigure(full)}).state);
    const editFrom = attach.doc.toString().indexOf('old');
    const insert = 'replacement';
    const edited = complete(attach.update({changes: {from: editFrom, to: editFrom + 3, insert}}).state);
    const remove = complete(edited.update({effects: slot.reconfigure(pythonLanguage)}).state);
    const detach = complete(remove.update({effects: slot.reconfigure([])}).state);
    for (const state of [start, attach, edited, remove, detach, attach, start]) {
        const at = state.selection.main.head;
        lifecycle.push({sources: route(state), at, lines: Array.from({length: state.doc.lines}, (_, n) => units(state.doc.line(n + 1).text)),
            results: direct.map(source => result(source, state, at, false, '\n'))});
    }
    assert.equal(syntaxTree(start), syntaxTree(attach));
    assert.equal(syntaxTree(edited), syntaxTree(remove));
    for (const [before, after] of [[start, attach], [edited, remove]]) {
        const options = state => run(localCompletionSource, state, state.selection.main.head, false).options;
        const first = options(before), second = options(after);
        assert.notEqual(first, second);
        assert.equal(first.length, second.length);
        assert(first.every((item, i) => item === second[i]));
    }
    emit({kind: 'lifecycle', edit: [editFrom, editFrom + 3, units(insert)], lifecycle});

    function apply(name, lines, at, end, source, index) {
        const separator = '::';
        const state = create(lines, at, full, separator, end);
        const got = run(source, state, at, false);
        const item = got.options[index];
        let annotations;
        const view = {state, dispatch: spec => {
            const tr = spec.startState ? spec : view.state.update(spec);
            annotations ??= [tr.annotation(pickedCompletion) === item, tr.isUserEvent('input.complete'), tr.scrollIntoView];
            view.state = tr.state;
        }};
        if (item.apply) item.apply(view, item, got.from, got.to ?? at);
        else view.dispatch({...insertCompletionText(state, item.label, got.from, got.to ?? at),
            annotations: [pickedCompletion.of(item), Transaction.userEvent.of('input.complete')]});
        assert.deepEqual(annotations, [true, true, true]);
        const after = Array.from({length: view.state.doc.lines}, (_, n) => units(view.state.doc.line(n + 1).text));
        const selections = [];
        do {
            selections.push(view.state.selection.ranges.map(r => [r.anchor, r.head]));
        } while (nextSnippetField(view));
        emit({kind: 'apply', name, lines: lines.map(units), at, end, separator: units(separator),
            source: names.get(source), index, option: option(item), after, selections, annotations});
    }
    for (const [index, item] of catalog.entries()) if (item.apply) {
        const [lines, at] = marked('# 😀\ud800\nif ok:\n  xx¦tail');
        apply(`${item.label}: ${item.detail}`, lines, at, at + 4, globalCompletion, index);
    }
    const [splitLines, splitAt] = marked('# 😀\udc00\n😀local = 1\n\ud83d¦\ude00lo');
    apply('local label at a split pair', splitLines, splitAt, splitAt, localCompletionSource, 0);
    const [stringLines, stringAt] = marked('# \ud800\npri¦');
    apply('built-in string', stringLines, stringAt, stringAt, globalCompletion, catalog.findIndex(o => o.label === 'print'));
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
