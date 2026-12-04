// node javascript_local_utf16.mjs <local npm archives> > javascript_local_utf16.jsonl
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {setTimeout as wait} from 'node:timers/promises';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local SHA-512-pinned npm archives');
const archives = resolve(process.argv[2]);
const scratch = mkdtempSync(join(tmpdir(), 'javascript-local-utf16.'));
const units = text => text.split('').map(ch => ch.charCodeAt(0));
const emit = row => console.log(JSON.stringify(row));
try {
    const {load, pins, installed} = pinnedModules(archives, scratch);
    // Block the shared loader's download fallback. It verifies each archive it uses.
    for (const {name, version} of pins.values()) {
        const path = join(archives, name.replace('/', '__'), `${name.split('/').at(-1)}-${version}.tgz`);
        assert(existsSync(path), `missing offline archive: ${path}`);
    }
    assert.equal(pins.get('@codemirror/lang-javascript').version, '6.2.5');
    assert.equal(pins.get('@lezer/javascript').version, '1.5.7');
    const {Compartment, EditorSelection, EditorState, Prec, Text} = await load('@codemirror/state');
    const {forceParsing, language, languageDataProp, syntaxTree} = await load('@codemirror/language');
    const {ViewPlugin} = await load('@codemirror/view');
    const {acceptCompletion, autocompletion, CompletionContext, completionStatus, currentCompletions, pickedCompletion,
        setSelectedCompletion, startCompletion} = await load('@codemirror/autocomplete');
    const {javascript, javascriptLanguage, jsxLanguage, localCompletionSource, tsxLanguage,
        typescriptLanguage} = await load('@codemirror/lang-javascript');
    const {jsonLanguage} = await load('@codemirror/lang-json');
    const dialects = {js: javascriptLanguage, ts: typescriptLanguage, jsx: jsxLanguage, tsx: tsxLanguage};
    const data = (state, at) => state.languageDataAt('autocomplete', at, -1);
    const run = (state, at, explicit) => localCompletionSource(new CompletionContext(state, at, explicit));
    const option = item => {
        assert.deepEqual(Object.keys(item).sort(), ['label', 'type']);
        return [units(item.label), item.type];
    };
    const lines = state => Array.from({length: state.doc.lines}, (_, i) => units(state.doc.line(i + 1).text));
    const selection = state => state.selection.ranges.map(range => [range.anchor, range.head]);
    function complete(state) {
        if (!state.facet(language)) return state;
        const view = {state, dispatch(spec) { this.state = this.state.update(spec).state; }};
        assert(forceParsing(view, state.doc.length, 5000));
        return view.state;
    }
    function create(lines, extensions, separator = '\n', ranges = [[0, 0]], main = 0) {
        return complete(EditorState.create({doc: Text.of(lines),
            extensions: [EditorState.lineSeparator.of(separator), EditorState.allowMultipleSelections.of(true), extensions],
            selection: EditorSelection.create(ranges.map(([anchor, head]) => EditorSelection.range(anchor, head)), main)}));
    }
    function marked(markup) {
        const parts = markup.split('¦');
        let at = 0;
        return [parts.join('').split('\n'), parts.slice(0, -1).map(text => at += text.length)];
    }
    const samples = [[''], ['abc_19'], ['19'], ['a b'], ['$'], ['a$', 'b'], ['é'], ['\u00a0'], ['\u00a1'],
        ['\ufeff'], ['\u2028'], ['\uffff'], ['\x85'], ['𐐀'], ['\ud800'], ['\udc00'], ['a\n'],
        ['a', 'b'], ['a\u0000'], ['a', '']];
    const configured = javascriptLanguage.configure({strict: true}, 'configured JS');
    const rootless = configured.configure({props: [languageDataProp.add(type => type.isTop ? null : undefined)]});
    const custom = () => null;
    const customData = javascriptLanguage.data.of({autocomplete: custom});
    const localPart = {};
    for (const [name, parser] of Object.entries(dialects)) {
        const bundle = javascript({typescript: name.includes('ts'), jsx: name.includes('x')});
        assert.equal(bundle.language, parser);
        // Observe the two stock data extensions without installing the JSX input handler.
        const [fixed, local] = bundle.support;
        const observed = data(create(['word'], [parser, fixed, local]), 4);
        assert.equal(observed.length, 2);
        assert.equal(observed[1], localCompletionSource);
        assert.notEqual(observed[0], localCompletionSource);
        assert.deepEqual(data(create(['word'], [parser, local]), 4), [localCompletionSource]);
        localPart[name] = local;
    }
    emit({kind: 'pins', archives: [...installed.keys()].sort().map(name => {
        const {version, integrity} = pins.get(name);
        return [name, version, integrity];
    })});
    emit({kind: 'samples', lines: samples.map(lines => lines.map(units))});
    function result(state, at, explicit) {
        const got = run(state, at, explicit);
        if (got === null) return null;
        return {from: got.from, to: got.to ?? null, filter: got.filter !== false, options: got.options.map(option),
            valid: samples.map(lines => got.validFor.test(lines.join(state.lineBreak)))};
    }
    function query(dialect, name, lines, ats, separator = '\n', dense = false) {
        const state = create(lines, [dialects[dialect], localPart[dialect]], separator);
        emit({kind: 'query', dialect, name, dense, lines: lines.map(units), separator: units(separator), checks: ats.map(at => {
            assert.deepEqual(data(state, at), [localCompletionSource]);
            const path = [];
            for (let node = syntaxTree(state).resolveInner(at, -1); node; node = node.parent) path.push(node.name);
            return {at, path, results: [false, true].map(explicit => {
                const got = result(state, at, explicit);
                if (dense && got) delete got.valid;
                return got;
            })};
        })});
    }
    for (const [dialect, name, markup] of [
        ['js', 'empty', '¦'],
        ['js', 'word at start, middle and end', '¦wo¦rd¦ ¦'],
        ['js', 'short whole nodes', `return¦ 19¦; ${'1'.repeat(19)}¦; ${'1'.repeat(20)}¦; ${'v'.repeat(40)}¦;`],
        ['js', 'declarations and shadowing in source order', 'let same; function outer(arg = seed, ...rest) { let same; { const same = 2; q¦; let later; function nested(hidden) {} } q¦; } q¦; let last;'],
        ['js', 'imports, destructuring and raw spelling', 'import d, {name as aliased, plain} from "m"; import * as ns from "n"; const {a: renamed, b, ...rest} = ns; let [one,, two] = d; let \\u0061; let café$; q¦;'],
        ['js', 'class expressions, method scopes and loops', 'let root; const c = class Named { m(arg) { const local = 1; q¦; } }; class Cls { #prop = 1; get k() { q¦; } } for (const item of list) { q¦; } q¦;'],
        ['js', 'catch, function expression and arrow', 'try { let hidden; } catch ({message}) { q¦; } const fn = function named(a) { q¦; }; const arrow = (b) => q¦; q¦;'],
        ['js', 'comments, literals and interpolation', 'let local; ¦// com¦ment\ud800¦\n/* block\r\udc00¦ */ let a = ¦"str¦ing"¦; const r = /r[e¦]g/¦; `tem¦plate ${sub¦st} tex¦t`¦;'],
        ['js', 'definitions, methods, labels and members', 'let lo¦cal; mark¦er: { break mark¦er; } const o = {pr¦op: 1, [ke¦y]: 2}; class C { #fi¦eld = 1; m() { this.#fi¦eld; } } o.¦pro¦p; o?.¦pro¦p; o[ke¦y];'],
        ['js', 'missing member and assignment', 'let keep; obj.¦\nlet later = ¦;\nq¦;'],
        ['js', 'unterminated comment', 'let keep; /* text\ud800¦'],
        ['js', 'unterminated string', 'let keep; const x = "text\udc00¦'],
        ['js', 'unterminated template', 'let keep; `text\ud800¦'],
        ['js', 'supplementary binding and middle of a pair', '/** 😀\udc00 */ let 𐐀label; let é$; \ud801¦\udc00tail; 𐐀ta¦il;'],
        ['js', 'lone surrogates in recovered syntax', 'const a\ud800¦b; q¦; const c\udc00¦d; q¦;'],
        ['ts', 'type bindings, generic scope and declarations', 'interface Shape<T> { key: T } type Alias<U> = U; enum Color { Red } namespace Outer { export const inner = 1; q¦; } class Box<T> { method<U>(arg: U): T { let local; q¦; } } const fn = <T,>(arg: T) => q¦; q¦;'],
        ['ts', 'types and property shields', 'type Al¦ias<T¦> = {field¦: T¦}; let name: Ali¦as<string>; obj?.¦mem¦ber;'],
        ['jsx', 'tag nodes vs expressions', 'const local = 1; const x = <¦ns:Bo¦x att¦r="😀\ud800¦" other={value¦}>te\udc00¦xt{lo¦cal}<Item />¦</ns:Bo¦x>¦; q¦;'],
        ['jsx', 'fragment and embedded arrow', 'const a = <>¦text¦{items.map(item => <B value={it¦em} />)}¦</>¦;'],
        ['jsx', 'incomplete attribute expression', 'let keep; const a = <Box x={fi¦rst.¦'],
        ['tsx', 'type arguments and escapes', 'type Local = string; const v = <Box<Loc¦al> x={w as Loc¦al}>text¦{ex¦pr}</B¦ox>; const f = <T,>(arg: T) => ar¦g;'],
        ['tsx', 'unclosed JSX text', 'type Local = string; const v = <Box>text\udc00¦'],
    ]) query(dialect, name, ...marked(markup));
    for (const [dialect, name, source] of [
        ['js', 'all literal and member boundaries', 'let v; `a\\n${v}`; /a/u; "z"; v?.big; v[a]; /*x*/'],
        ['jsx', 'all JSX tag and expression boundaries', 'let v; <C a="😀" b={v}>😀{v}<C/>\n</C>'],
        ['tsx', 'all JSX and type boundaries', 'type T = string; <C<T> a={v as T}>{v}</C>'],
        ['js', 'recovery at optional access', 'let v; v?.'],
        ['js', 'recovery at open regexp', 'let v; /ab'],
        ['js', 'recovery at private member', 'let v; class C { m() { this.# } }'],
        ['js', 'recovery at a split comment terminator', 'let v; /* a*\n/ b'],
        ['js', 'recovery at an open template interpolation', 'let v; `a${v.'],
        ['jsx', 'recovery at half a closing tag', 'let v; <A>text</'],
        ['jsx', 'recovery at open JSX attributes', 'let v; <A prop="text'],
        ['jsx', 'recovery at incomplete JSX expression', 'let v; <A b={v.'],
        ['tsx', 'recovery at type argument in JSX', 'type T = string; <A<T'],
        ['js', 'missing function body', 'let outer; function fn(p = zz) '],
        ['js', 'unfinished block with scopes', 'let outer; function f(q) { if (a) { let inner; i'],
        ['js', 'unterminated arrow and call', 'const v = (outer) => arg => run(arg, '],
        ['js', 'partial function parameter pattern', 'function f({ a: x = key, b: y '],
        ['js', 'partial nested destructuring', 'const {a: [x, y], b: {c '],
        ['js', 'unclosed default property access then binding', 'function f(x = a., y) { y; } z;'],
        ['js', 'open regex character range', 'let x; const r = /[ab; let y;'],
        ['js', 'open string before newline and declaration', 'let x; "abc\nlet y; z;'],
        ['jsx', 'attribute with a space and unterminated quote', 'let x; <A x="abc\n<Other/>'],
        ['jsx', 'missing inner closing tag', 'let x; <A><B>text</A>; y;'],
        ['jsx', 'malformed JSX attribute member', 'let x; <A y={o. z="😀"/>'],
        ['tsx', 'partial generic arrow in TSX', 'type T = A; const f = <A,>(x: A) => '],
        ['ts', 'partial generic arrow in TS', 'type T = A; const f = <A>(x: A) => '],
        ['ts', 'missing generic declaration closer', 'function f<T(arg: T) { q; } r;'],
        ['ts', 'unfinished type namespace', 'namespace N { interface X<Y> {prop: Y; '],
    ]) query(dialect, name, source.split('\n'), Array.from({length: source.length + 1}, (_, i) => i), '\n', true);
    query('js', 'whole-range word with separator units', ['x', 'y'], [0, 2, 3], '\ud800');
    query('js', 'whole-range word with punctuation separator', ['x', 'y'], [0, 2, 3], '::');
    query('js', 'embedded CR, LF and unpaired units in stored lines', ['// a\rlet second;\ud800', 'const x = `line\ntext\udc00`; q;'], [4, 12, 25, 39, 44], '::');

    function route(state, at) {
        return data(state, at).map(source => {
            assert(source === localCompletionSource || source === custom);
            return source === localCompletionSource ? 'local' : 'custom';
        });
    }
    const js = [javascriptLanguage, localPart.js];
    for (const [name, ext] of [
        ['bare', []], ['parser only', javascriptLanguage], ['support only', localPart.js],
        ['same support twice', [js, js]], ['fresh support', [js, javascript().support[1]]],
        ['precedence', [Prec.low(javascript().support[1]), js, Prec.high(customData)]],
        ['JSON wins', [js, Prec.high(jsonLanguage)]], ['TS wins over JS', [js, Prec.high(typescriptLanguage)]],
        ['JS wins over JSON', [Prec.high(js), jsonLanguage]], ['configured', [configured, localPart.js]],
        ['rootless', [rootless, localPart.js]],
    ]) {
        const state = create(['let local; word;'], ext);
        emit({kind: 'route', name, sources: route(state, 15), direct: result(state, 15, true)});
    }
    const foreign = create(['123'], [js, Prec.high(jsonLanguage)]);
    assert.deepEqual(route(foreign, 2), []);
    emit({kind: 'foreign', results: [false, true].map(explicit => result(foreign, 2, explicit))});

    const slot = new Compartment();
    const [editLines, [at]] = marked('/* 😀\ud800 */ let outer;\nfunction f(arg) { let 𐐀old; q¦; }');
    const initial = create(editLines, slot.of(javascriptLanguage), '::', [[at, at]]);
    const switchTo = (state, extension) => complete(state.update({effects: slot.reconfigure(extension)}).state);
    const attached = switchTo(initial, js);
    const rename = attached.doc.toString().indexOf('old');
    const insert = 'replacement';
    const edited = complete(attached.update({changes: {from: rename, to: rename + 3, insert}}).state);
    const removed = switchTo(edited, javascriptLanguage);
    const detached = switchTo(removed, []);
    for (const [before, after] of [[initial, attached], [edited, removed]]) {
        assert.equal(syntaxTree(before), syntaxTree(after));
        const options = state => run(state, state.selection.main.from, false).options;
        const first = options(before), second = options(after);
        assert.notEqual(first, second);
        assert.equal(first.length, second.length);
        assert(first.every((item, i) => item === second[i]));
    }
    emit({kind: 'lifecycle', edit: [rename, rename + 3, units(insert)], snapshots:
        [initial, attached, edited, removed, detached, attached, initial].map(state => {
            const at = state.selection.main.from;
            return {sources: route(state, at), at, lines: lines(state), result: result(state, at, false)};
        })});

    async function pick(name, dialect, doc, ranges, main, label, type) {
        // Drive the real pinned completion plugin and its public commands without
        // mounting a view or a tooltip. Only state and update delivery are stubbed.
        const separator = '::';
        const ext = autocompletion({interactionDelay: 0,
            compareCompletions: (a, b) => a.label < b.label ? -1 : a.label > b.label ? 1 : 0});
        const pluginSpec = ext.find(ext => ext instanceof ViewPlugin);
        assert(pluginSpec);
        const state = create(doc, [dialects[dialect], localPart[dialect], ext], separator, ranges, main);
        let picked = null;
        const view = {state, dispatch(spec) {
            const startState = this.state, tr = startState.update(spec);
            this.state = tr.state;
            if (tr.annotation(pickedCompletion)) picked = tr;
            plugin.update({startState, state: tr.state, transactions: [tr], selectionSet: !!tr.selection, docChanged: tr.docChanged});
        }};
        const plugin = pluginSpec.create(view);
        assert(startCompletion(view));
        for (let i = 0; i < 100 && completionStatus(view.state) === 'pending'; i++) await wait(5);
        assert.notEqual(completionStatus(view.state), 'pending');
        const items = currentCompletions(view.state);
        const index = label === null ? null : items.findIndex(item => item.label === label && item.type === type);
        if (index === null) {
            assert.deepEqual(items, []);
            assert.equal(acceptCompletion(view), false);
            assert.equal(view.state.doc, state.doc);
        } else {
            assert(index >= 0, name);
            setSelectedCompletion(view, index);
            assert(acceptCompletion(view));
            assert.equal(picked.annotation(pickedCompletion), items[index]);
            assert(picked.isUserEvent('input.complete') && picked.scrollIntoView);
        }
        emit({kind: 'pick', name, dialect, lines: doc.map(units), ranges, main, separator: units(separator),
            rows: items.map(option), index, after: lines(view.state), selection: selection(view.state)});
    }
    const [pairDoc, pair] = marked('/*😀\ud800*/ let 𐐀label;\n𐐀¦tail;\n𐐀¦tail;\noth¦er;');
    await pick('supplementary label and matching secondary prefix', 'js', pairDoc, pair.map(at => [at, at]), 0, '𐐀label', 'variable');
    await pick('a partial surrogate is not a ranked candidate', 'js', pairDoc, [[pair[0] - 1, pair[0] - 1]], 0, null);
    const [shadowDoc, [shadow]] = marked('let same; let same; function scope() { let same; function same() {} sa¦tail; }');
    await pick('duplicate same-kind names and a different kind', 'js', shadowDoc, [[shadow + 4, shadow]], 0, 'same', 'variable');
    const [tsxDoc, [tsxAt]] = marked('type Name = 1; const café$ = <B>{v}</B>; const x = <C value={ca¦tail as Name} />;');
    await pick('exact label in a TSX expression', 'tsx', tsxDoc, [[tsxAt, tsxAt]], 0, 'café$', 'variable');
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
