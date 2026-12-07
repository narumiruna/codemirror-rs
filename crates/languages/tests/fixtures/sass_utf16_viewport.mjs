// node crates/languages/tests/fixtures/sass_utf16_viewport.mjs <local npm archives>
import assert from 'node:assert/strict';
import {stoppedTree} from './stylesheet_cutoff.mjs';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local npm archives');
const scratch = mkdtempSync(join(tmpdir(), 'sass-utf16-viewport-'));
const idle = new Map();
let ticket = 0;
const now = () => 4_000_000;
const saved = [Date.now, globalThis.setTimeout, globalThis.requestIdleCallback, globalThis.cancelIdleCallback];
globalThis.requestIdleCallback = fn => (idle.set(++ticket, fn), ticket);
globalThis.cancelIdleCallback = id => idle.delete(id);
const units = text => Array.from({length: text.length}, (_, i) => text.charCodeAt(i));
const separator = '|';
const emit = value => console.log(JSON.stringify(value));

function rows(tree) {
    const result = [];
    let depth = 0;
    tree.iterate({enter(n) { result.push([depth++, n.type.id, n.name, n.from, n.to]); }, leave() { depth--; }});
    return result;
}
function fingerprint(tree) {
    const data = rows(tree);
    let hash = 0xcbf29ce484222325n;
    for (const byte of Buffer.from(JSON.stringify(data)))
        hash = BigInt.asUintN(64, (hash ^ BigInt(byte)) * 0x100000001b3n);
    return [data.length, hash.toString(16).padStart(16, '0')];
}
function* buffers(tree) {
    for (const child of tree.children ?? []) {
        yield child;
        yield* buffers(child);
    }
}
function timed(fn) {
    let calls = 0;
    Date.now = () => now() + (++calls > 130 ? 21 : 0);
    try { return fn(); } finally { Date.now = now; }
}

try {
    const {load, pins, installed} = pinnedModules(resolve(process.argv[2]), scratch, {offline: true});
    const {sass, sassCompletionSource} = await load('@codemirror/lang-sass');
    const {EditorState, Text} = await load('@codemirror/state');
    const {CompletionContext} = await load('@codemirror/autocomplete');
    const {Language, LRLanguage, defineLanguageFacet, ensureSyntaxTree, foldable, getIndentation,
        languageDataProp, matchBrackets, syntaxParserRunning, syntaxTree, syntaxTreeAvailable} = await load('@codemirror/language');
    assert.equal(pins.get('@codemirror/lang-sass').version, '6.0.2');
    assert.equal(pins.get('@lezer/sass').version, '1.1.0');
    emit({pins: [...installed.keys()].sort().map(name => [name, pins.get(name).version, pins.get(name).integrity])});
    const linePolicy = EditorState.lineSeparator.of(separator);
    const context = state => state.field(Language.state).context;
    const prefix = state => [context(state).treeLen, syntaxTree(state).length];
    const toRange = range => range ? [range.from, range.to] : null;
    const completion = (state, pos, explicit) => {
        const result = sassCompletionSource(new CompletionContext(state, pos, explicit));
        return result ? [result.from, result.options.map(option => option.label)] : null;
    };
    Date.now = now;
    globalThis.setTimeout = fn => (fn(), 0);
    for (const indented of [false, true]) {
        const dialect = indented ? 'indented' : 'scss';
        const output = (step, fields) => emit({dialect, step, ...fields});
        const stock = sass({indented});
        const parser = stock.language.parser;
        const comment = '  /*\ud800😀\udc00\rcontent\n    next';
        const head = indented
            ? ['.a .b', comment, '    stored*/', '  .nested', '     $early: red', '     color: $early', '  x: 0']
            : ['.a .b {', comment, '    stored*/', '  .nested {', '     $early: red;', '     color: $early;', '  }', '  x: 0;', '}'];
        const repeat = indented ? ['a', '  z: 0'] : ['a{z:0}'], count = 1000;
        const tail = indented
            ? ['$late: blue', '.b', '  color: $la', '  content: "🦀"', '  width: (1px + 2px)']
            : ['$late: blue;', '.b {', '  color: $la;', '  content: "🦀";', '  width: (1px + 2px);', '}'];
        const lines = [...head, ...Array(count).fill(repeat).flat(), ...tail];
        const doc = Text.of(lines), source = doc.toString(), viewport = {from: 0, to: 4200};
        assert.deepEqual(doc.toJSON(), lines);
        const split = source.indexOf('😀') + 1, tailEdit = source.lastIndexOf('blue');
        const at = [source.lastIndexOf('$early') + 6, source.lastIndexOf('$la') + 3];
        const contextEdit = source.indexOf('  x: 0');
        const tailLine = head.length + count * repeat.length + 2;
        const tailBracket = source.lastIndexOf('(');
        output('input', {head: head.map(units), tail: tail.map(units), repeat: repeat.map(units),
            count, split, tailEdit, at, tailLine, tailBracket, contextEdit, viewport: viewport.to,
            line3: [doc.line(3).from, doc.line(3).to]});
        const config = () => EditorState.create({doc, extensions: [linePolicy, stock]});
        const fold = state => {
            const line = state.doc.line(tailLine);
            return toRange(foldable(state, line.from, line.to));
        };
        function snapshot(step, state) {
            const bracket = matchBrackets(state, tailBracket, 1);
            output(step, {prefix: prefix(state), done: syntaxTreeAvailable(state), nodes: fingerprint(syntaxTree(state)),
                fold: fold(state), indent: getIndentation(state, state.doc.line(tailLine + 1).from) ?? null,
                bracket: toRange(bracket?.matched ? bracket.end : null),
                completions: at.map(pos => [true, false].map(explicit => completion(state, pos, explicit))),
                sources: state.languageDataAt('autocomplete', at[1]).length});
        }
        const initial = config(), initialTree = syntaxTree(initial);
        snapshot('initial', initial);
        output('initial timeout', {prefix: prefix(timed(config))});
        const edit = {from: split, to: split + 1, insert: 'x'};
        output('unexpired edit', {prefix: prefix(initial.update({changes: edit}).state)});
        snapshot('edited', timed(() => initial.update({changes: edit}).state));

        const manual = config(), published = syntaxTree(manual);
        const ready = ensureSyntaxTree(manual, doc.length);
        assert(ready && syntaxTreeAvailable(manual) && syntaxTree(manual) === published);
        assert.equal(fold(manual), null);
        assert.equal(completion(manual, at[1], true), null);
        const adopted = manual.update({}).state;
        assert.equal(syntaxTree(adopted), ready);
        output('manual', {privateLength: ready.length, publishedLength: published.length, fold: fold(adopted)});

        const view = {
            state: timed(() => initial.update({changes: edit}).state), viewport, hasFocus: true,
            plugin(plugin) { return this.worker ??= plugin.create(this); },
            dispatch(spec) {
                const tr = this.state.update(spec);
                this.state = tr.state;
                this.worker?.update({view: this, docChanged: tr.docChanged, selectionSet: !!tr.selection});
            },
        };
        function wake() {
            assert.equal(idle.size, 1);
            const [[id, fn]] = idle;
            idle.delete(id);
            fn({timeRemaining: () => 100});
        }
        assert(syntaxParserRunning(view));
        wake();
        snapshot('idle viewport', view.state);
        assert(!syntaxTreeAvailable(view.state));
        wake();
        snapshot('idle EOF', view.state);
        assert(syntaxTreeAvailable(view.state) && !syntaxParserRunning(view));
        assert.deepEqual(rows(syntaxTree(view.state)), rows(parser.parse(view.state.doc.toString())));
        assert.equal(syntaxTree(initial), initialTree);

        const full = view.state, tailChange = {from: tailEdit, to: tailEdit + 4, insert: 'tealish'};
        const cold = EditorState.create({doc: full.doc, extensions: [linePolicy, stock]});
        context(cold).updateViewport({from: 0, to: doc.length});
        timed(() => view.dispatch({changes: tailChange}));
        const coldEdit = timed(() => cold.update({changes: tailChange}).state);
        assert.equal(coldEdit.doc.toString(), view.state.doc.toString());
        const priorChildren = new Set(buffers(syntaxTree(full)));
        const shared = [...buffers(syntaxTree(view.state))].some(child => priorChildren.has(child));
        output('fragments', {cold: prefix(coldEdit), warm: prefix(view.state), shared});
        const cutoff = indented ? 355 : 333;
        const stopped = stoppedTree(parser, view.state.doc.toString(), cutoff);
        output('published prefix fork', {prefix: [cutoff, stopped.length], nodes: fingerprint(stopped)});
        view.worker.destroy();
        // Compare against a fresh parse of the same final source, not the reused fragment tree.
        output('tail EOF', {nodes: fingerprint(parser.parse(coldEdit.doc.toString()))});
        const contextHead = head.join('\n');
        const contextSource = contextHead.slice(0, split) + 'x' + contextHead.slice(split + 1);
        const contextTree = (pos, insert) => fingerprint(parser.configure({strict: true})
            .parse(contextSource.slice(0, pos) + insert + contextSource.slice(pos)));
        output('context EOF', {unread: contextTree(contextEdit, '   '), observed: contextTree(at[0], '0')});

        const alternate = defineLanguageFacet({probe: 'alternate'});
        const strictParser = parser.configure({top: 'Styles', strict: true, props: [
            languageDataProp.add(type => type.name === 'Styles' ? alternate : undefined),
        ]});
        const configured = new LRLanguage(alternate, strictParser, 'sass');
        const partial = EditorState.create({doc, extensions: [linePolicy, configured, stock.support]});
        snapshot('configured partial', partial);
        assert.deepEqual(partial.languageDataAt('probe', split), ['alternate']);
        const smallLines = indented ? ['/*😀\rcontent*/', '$v: 1', 'x: $v', 'y: 2']
            : ['/*😀\rcontent*/', '$v: 1; x: $v; y: 2'];
        const smallDoc = Text.of(smallLines), smallSource = smallDoc.toString();
        const small = EditorState.create({doc: smallDoc, extensions: [linePolicy, configured, stock.support]});
        const bad = {from: smallSource.indexOf('y: 2'), insert: '\0'};
        let offset;
        assert.throws(() => small.update({changes: bad}).state, error => {
            const match = /^No parse at (\d+)$/.exec(error.message);
            assert(match, error.message);
            offset = Number(match[1]);
            return error instanceof SyntaxError;
        });
        const invalid = smallDoc.replace(bad.from, bad.from, Text.of([bad.insert]));
        assert.throws(() => EditorState.create({doc: invalid, extensions: [linePolicy, configured]}),
            {name: 'SyntaxError', message: `No parse at ${offset}`});
        const permissive = parser.configure({top: 'Styles'});
        const recovered = permissive.parse(smallSource.slice(0, bad.from) + bad.insert + smallSource.slice(bad.from));
        const probe = smallSource.indexOf('😀') + 1, variable = smallSource.lastIndexOf('$v') + 2;
        output('strict', {lines: smallLines.map(units), badAt: bad.from, offset, probe, variable,
            nodes: fingerprint(syntaxTree(small)), recovered: fingerprint(recovered),
            data: small.languageDataAt('probe', probe), sources: small.languageDataAt('autocomplete', variable).length,
            direct: completion(small, variable, true)});
    }
} finally {
    [Date.now, globalThis.setTimeout, globalThis.requestIdleCallback, globalThis.cancelIdleCallback] = saved;
    rmSync(scratch, {recursive: true, force: true});
}
