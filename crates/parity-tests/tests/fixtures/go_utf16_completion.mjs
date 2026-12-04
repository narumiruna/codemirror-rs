// node crates/parity-tests/tests/fixtures/go_utf16_completion.mjs <local-archive-root>
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local npm archives');
const archives = resolve(process.argv[2]);
const scratch = mkdtempSync(join(tmpdir(), 'go-utf16-completion-'));
const units = text => Array.from({length: text.length}, (_, i) => text.charCodeAt(i));
const emit = row => console.log(JSON.stringify(row));

try {
    const {pins, load} = pinnedModules(archives, scratch);
    for (const {name, version} of pins.values()) {
        const file = join(archives, name.replace('/', '__'), `${name.split('/').at(-1)}-${version}.tgz`);
        assert(existsSync(file), `missing offline archive: ${file}`);
    }
    const {go, goLanguage, localCompletionSource, snippets} = await load('@codemirror/lang-go');
    const {jsonLanguage} = await load('@codemirror/lang-json');
    const {CompletionContext, nextSnippetField} = await load('@codemirror/autocomplete');
    const {EditorState, Prec, Text} = await load('@codemirror/state');
    const {forceParsing, indentUnit} = await load('@codemirror/language');
    const full = go(), fresh = go();
    const sources = (state, at) => state.languageDataAt('autocomplete', at, -1);
    function view(lines, pos, extensions) {
        const view = {
            state: EditorState.create({doc: Text.of(lines), selection: {anchor: pos}, extensions: [
                EditorState.lineSeparator.of('::'), indentUnit.of('   '), extensions,
            ]}),
            dispatch(tr) { view.state = tr.state; },
        };
        assert(forceParsing(view, view.state.doc.length, 5000));
        return view;
    }
    const option = ({label, detail, type, apply}) => [units(label), detail ?? null, type, !!apply];
    const base = view(['package p', ''], 10, full).state;
    const [fixed, local] = sources(base, 10);
    assert.equal(local, localCompletionSource);
    const [freshFixed, freshLocal] = sources(view(['package p', ''], 10, fresh).state, 10);
    const custom = () => null;
    const customData = goLanguage.data.of({autocomplete: custom});
    for (const [name, extensions] of [
        ['parser only', goLanguage],
        ['full', full],
        ['same extension twice', [full, full]],
        ['fresh bundles', [full, fresh]],
        ['precedence', [full, Prec.high(customData), Prec.low(fresh)]],
        ['inactive Go', [Prec.high(jsonLanguage), full]],
        ['active Go', [jsonLanguage, Prec.high(full)]],
        ['configured Go', [goLanguage.configure({}), full]],
    ]) {
        const actual = sources(view(['package p', ''], 10, extensions).state, 10);
        emit({kind: 'routing', name, sources: actual.map(fn => {
            if (fn === fixed) return 'fixed';
            if (fn === freshFixed) return 'fresh fixed';
            if (fn === local && fn === freshLocal) return 'local';
            if (fn === custom) return 'custom';
            assert.fail('unexpected source');
        })});
    }
    const fixedOptions = fixed(new CompletionContext(base, 10, true)).options;
    assert.deepEqual(fixedOptions.slice(0, snippets.length), snippets);
    emit({kind: 'catalog', options: fixedOptions.map(option)});

    const validInputs = ['', '_', '0', '$', 'é🦀', '\ud800', '\udc00', 'a b', 'éx\n', '\u00a0', '\u00a1', 'x::y'];
    const scoped = ['package p', 'import alias "fmt"', 'var (', '  café, 🦀name = 1, 2', '  \ud800name = 3', ')',
        'const c = 1', 'type T = int', 'func f(param int) {', '  var before = 0', '  outer := 1', '  if x := 1; x > 0 {',
        '    var before = 2', '    _ = query', '    var later = 3', '  }', '  _ = outside', '}', 'func laterFunc() {}'];
    const suppressed = ['package p', 'func f() {', '  var def = "é🦀\ud800"', '  // line', '  /* block */',
        '  _ = obj.field', 'label:', '  _ = query', '}'];
    const long = 'x'.repeat(270);
    for (const [name, lines, marker, offset] of [
        ['inner scope', scoped, 'query', 3],
        ['outside nested scope', scoped, 'outside', 3],
        ['Unicode and lone surrogate definition', scoped, '\ud800name', 1],
        ['Unicode variable prefix', ['package p', 'func f() { _ = é🦀word }'], 'é🦀word', 2],
        ['definition name', suppressed, 'def', 3],
        ['string between surrogate halves', suppressed, '🦀', 1],
        ['line comment', suppressed, '// line', 7],
        ['block comment', suppressed, 'block', 3],
        ['field name', suppressed, '.field', 4],
        ['dot boundary', suppressed, '.field', 1],
        ['incomplete selector at EOF', ['package p', 'func f() {', '  obj.'], 'obj.', 4],
        ['missing selector field in block', ['package p', 'func f() {', '  obj.', '}'], 'obj.', 4],
        ['label', suppressed, 'label', 4],
        ['rune is not excluded', ['package p', "var r = 'x'"], "'x'", 2],
        ['explicit empty prefix', ['package p', 'var x = 1', ''], '1\n', 2],
        ['long ASCII prefix', ['package p', `func f() { _ = é${long} }`], long, long.length],
        ['prefix immediately after stored break', ['package p', 'var x = 1', 'var y = 2'], 'var y', 3],
        ['EOF in a line comment', ['package p', '// note'], 'note', 4],
        ['raw CRLF in a stored line', ['package p', 'func f() { _ = `a\r\n🦀\udc00`; _ = query }'], '\r\n', 1],
        ['after raw CRLF and lone surrogate', ['package p', 'func f() { _ = `a\r\n🦀\udc00`; _ = query }'], 'query', 2],
        ['implicit numeric node', ['package p', 'var x = 123'], '123', 2],
    ]) {
        const index = lines.join('\n').indexOf(marker);
        assert(index >= 0, name);
        const at = index + offset;
        const {state} = view(lines, at, full);
        const results = [false, true].map(explicit => sources(state, at).map(fn => {
            const result = fn(new CompletionContext(state, at, explicit));
            if (!result) return null;
            const valid = new RegExp(`^(?:${result.validFor.source})$`, result.validFor.flags);
            if (fn === fixed) assert.equal(result.options, fixedOptions);
            return {from: result.from, to: result.to ?? null,
                options: fn === fixed ? 'fixed' : result.options.map(option),
                valid: validInputs.map(input => valid.test(input))};
        }));
        emit({kind: 'query', name, lines: lines.map(units), at, validInputs: validInputs.map(units), results});
    }

    const editLines = ['package p', 'var prior = 1', 'func f() { _ = answer }'];
    const atEdit = editLines.join('\n').indexOf('answer') + 2;
    const editor = view(editLines, atEdit, full);
    const before = editor.state;
    const insert = 'é🦀\udc00later';
    const from = editLines.join('\n').indexOf('prior'), to = from + 'prior'.length;
    editor.dispatch(before.update({changes: {from, to, insert}}));
    assert(forceParsing(editor, editor.state.doc.length, 5000));
    const after = editor.state;
    const resultAt = state => {
        const at = state.selection.main.head;
        const result = local(new CompletionContext(state, at, false));
        return [at, result.from, result.options.map(option)];
    };
    emit({kind: 'edit', lines: editLines.map(units), at: atEdit, from, to, insert: units(insert),
        before: resultAt(before), after: resultAt(after)});

    const lines = ['package p', '/* 🦀\ud800 */', '  fu'];
    const at = lines.join('\n').length;
    for (let index = 0; index < snippets.length; index++) {
        const editor = view(lines, at, full);
        const result = fixed(new CompletionContext(editor.state, at, false));
        result.options[index].apply(editor, result.options[index], result.from, at);
        const selections = [];
        do {
            selections.push(editor.state.selection.ranges.map(({anchor, head}) => [anchor, head]));
        } while (nextSnippetField(editor));
        emit({kind: 'apply', index, lines: lines.map(units), at,
            after: editor.state.doc.toJSON().map(units), selections});
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
