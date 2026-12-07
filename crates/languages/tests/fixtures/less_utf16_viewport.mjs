// node crates/languages/tests/fixtures/less_utf16_viewport.mjs <local npm archives>
import assert from 'node:assert/strict';
import {stoppedTree} from './stylesheet_cutoff.mjs';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local npm archives');
const scratch = mkdtempSync(join(tmpdir(), 'less-utf16-viewport-'));
const idle = new Map();
let ticket = 0;
const now = () => 4_000_000;
const realNow = Date.now, realTimeout = globalThis.setTimeout;
globalThis.requestIdleCallback = fn => (idle.set(++ticket, fn), ticket);
globalThis.cancelIdleCallback = id => idle.delete(id);
const units = text => Array.from({length: text.length}, (_, i) => text.charCodeAt(i));
const emit = value => console.log(JSON.stringify(value));

try {
    const {load, pins, installed} = pinnedModules(resolve(process.argv[2]), scratch, {offline: true});
    const {less, lessLanguage, lessCompletionSource} = await load('@codemirror/lang-less');
    const {EditorState, Text} = await load('@codemirror/state');
    const {CompletionContext} = await load('@codemirror/autocomplete');
    const {Language, defineLanguageFacet, ensureSyntaxTree, foldable, getIndentation, languageDataProp,
        matchBrackets, syntaxParserRunning, syntaxTree, syntaxTreeAvailable} = await load('@codemirror/language');
    emit({pins: [...installed.keys()].sort().map(name => [name, pins.get(name).version, pins.get(name).integrity])});

    const head = ['/*\ud800😀\udc00\rcontent\nnext', 'stored*/', '.a .b {', '  @early: red;',
        '  color: @early;', '  width: (1px + 2px);', '  color: rgb(1, 2, 3);', '}'];
    const repeat = 'a{z:0}', count = 1200;
    const tail = ['@late: blue;', '.b {', '  color: @la;', '  content: "🦀";', '}'];
    const lines = [...head, ...Array(count).fill(repeat), ...tail], doc = Text.of(lines);
    assert.deepEqual(doc.toJSON(), lines);
    const source = doc.toString(), viewport = {from: 0, to: 4200};
    const split = source.indexOf('😀') + 1, tailEdit = source.lastIndexOf('blue');
    const at = [source.indexOf('@early;') + 6, source.lastIndexOf('@la;') + 3];
    const tailLine = head.length + count + 2;
    const tailBrace = source.lastIndexOf('{');
    emit({head: head.map(units), tail: tail.map(units), repeat: units(repeat), count,
        split, tailEdit, at, tailLine, tailBrace, viewport: viewport.to});

    const separator = EditorState.lineSeparator.of('|');
    const config = (extensions = []) => EditorState.create({doc, extensions: [separator, less(), extensions]});
    const context = state => state.field(Language.state).context;
    const prefix = state => [context(state).treeLen, syntaxTree(state).length];
    const fold = state => {
        const line = state.doc.line(tailLine);
        const range = foldable(state, line.from, line.to);
        return range ? [range.from, range.to] : null;
    };
    const rows = tree => {
        const result = [];
        let depth = 0;
        tree.iterate({enter(n) { result.push([depth++, n.type.id, n.name, n.from, n.to]); }, leave() { depth--; }});
        return result;
    };
    const fingerprint = tree => {
        const data = rows(tree);
        let hash = 0xcbf29ce484222325n;
        for (const byte of Buffer.from(JSON.stringify(data)))
            hash = BigInt.asUintN(64, (hash ^ BigInt(byte)) * 0x100000001b3n);
        return [data.length, hash.toString(16).padStart(16, '0')];
    };
    function snapshot(step, state) {
        const completions = at.map(pos => [true, false].map(explicit => {
            const result = lessCompletionSource(new CompletionContext(state, pos, explicit));
            return result ? [result.from, result.options.map(option => option.label)] : null;
        }));
        const bracket = matchBrackets(state, tailBrace, 1);
        emit({step, prefix: prefix(state), done: syntaxTreeAvailable(state),
            nodes: fingerprint(syntaxTree(state)), fold: fold(state),
            indent: getIndentation(state, state.doc.line(tailLine + 1).from) ?? null,
            bracket: bracket?.end ? [bracket.end.from, bracket.end.to] : null,
            completions, sources: state.languageDataAt('autocomplete', at[1]).length});
    }
    function timed(fn) {
        let calls = 0;
        Date.now = () => now() + (++calls > 130 ? 21 : 0);
        try { return fn(); } finally { Date.now = now; }
    }
    const change = insert => ({from: split, to: split + 1, insert});
    Date.now = now;
    const initial = config();
    snapshot('initial', initial);
    const initialTree = syntaxTree(initial);
    emit({step: 'initial timeout', prefix: prefix(timed(config))});
    emit({step: 'unexpired edit', prefix: prefix(initial.update({changes: change('x')}).state)});
    snapshot('edited', timed(() => initial.update({changes: change('x')}).state));

    const manual = config(), published = syntaxTree(manual);
    const ready = ensureSyntaxTree(manual, doc.length);
    assert(ready && syntaxTreeAvailable(manual) && syntaxTree(manual) === published);
    assert.equal(fold(manual), null);
    const adopted = manual.update({}).state;
    assert.equal(syntaxTree(adopted), ready);
    emit({step: 'manual', privateLength: ready.length, publishedLength: published.length, fold: fold(adopted)});

    let proposed;
    const filtered = config(EditorState.transactionFilter.of(tr => {
        if (!tr.docChanged) return tr;
        proposed = [tr.state.doc.sliceString(split, split + 1), prefix(tr.state)];
        return {changes: change('x')};
    }));
    const accepted = filtered.update({changes: change('y')}).state;
    emit({step: 'candidate', proposed, accepted: [accepted.doc.sliceString(split, split + 1), prefix(accepted)]});

    globalThis.setTimeout = fn => (fn(), 0);
    const view = {
        state: timed(() => initial.update({changes: change('x')}).state), viewport, hasFocus: true,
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
    assert.deepEqual(rows(syntaxTree(view.state)), rows(lessLanguage.parser.parse(view.state.doc.toString())));
    assert.equal(syntaxTree(initial), initialTree);
    const full = view.state;
    const tailChange = {from: tailEdit, to: tailEdit + 4, insert: 'teal'};
    const cold = EditorState.create({doc: full.doc, extensions: [separator, less()]});
    context(cold).updateViewport({from: 0, to: doc.length});
    const coldEdit = timed(() => cold.update({changes: tailChange}).state);
    timed(() => view.dispatch({changes: tailChange}));
    assert.equal(coldEdit.doc.toString(), view.state.doc.toString());
    function* buffers(tree) {
        for (const child of tree.children ?? []) {
            yield child;
            yield* buffers(child);
        }
    }
    const priorChildren = new Set(buffers(syntaxTree(full)));
    const shared = [...buffers(syntaxTree(view.state))].some(child => priorChildren.has(child));
    emit({step: 'fragments', cold: prefix(coldEdit), warm: prefix(view.state), shared});
    assert(shared);
    const cutoff = 309;
    const stopped = stoppedTree(lessLanguage.parser, view.state.doc.toString(), cutoff);
    emit({step: 'published prefix fork', prefix: [cutoff, stopped.length], nodes: fingerprint(stopped)});
    view.worker.destroy();

    const alternate = defineLanguageFacet({probe: 'alternate'});
    const {LRLanguage} = await load('@codemirror/language');
    const strict = lessLanguage.configure({strict: true, props: [
        languageDataProp.add(type => type.name === 'StyleSheet' ? alternate : undefined),
    ]});
    // LRLanguage.configure preserves its own data facet. Override the root on
    // the actual parser, as a separate LRLanguage with these configured rows.
    const configured = new LRLanguage(alternate, strict.parser, 'less');
    const smallLines = ['/*😀\rcontent\nnext', 'stored*/', 'a { x:1px; y:0 }'];
    const smallDoc = Text.of(smallLines);
    const small = EditorState.create({doc: smallDoc, extensions: [separator, configured, less().support]});
    const bad = {from: smallDoc.toString().indexOf('y:0'), insert: '\0'};
    let offset;
    assert.throws(() => small.update({changes: bad}).state, error => {
        const match = /^No parse at (\d+)$/.exec(error.message);
        assert(match, error.message);
        offset = Number(match[1]);
        return error instanceof SyntaxError;
    });
    const invalid = smallDoc.replace(bad.from, bad.from, Text.of([bad.insert]));
    assert.throws(() => EditorState.create({doc: invalid, extensions: [separator, configured]}),
        {name: 'SyntaxError', message: `No parse at ${offset}`});
    const recovered = EditorState.create({doc: smallDoc, extensions: [separator, less()]}).update({changes: bad}).state;
    emit({step: 'strict', lines: smallLines.map(units), badAt: bad.from, offset,
        nodes: fingerprint(syntaxTree(small)), recovered: fingerprint(syntaxTree(recovered)),
        probe: small.languageDataAt('probe', 4), sources: small.languageDataAt('autocomplete', 4).length});
} finally {
    Date.now = realNow;
    globalThis.setTimeout = realTimeout;
    rmSync(scratch, {recursive: true, force: true});
}
