// node crates/languages/tests/fixtures/java_stock_viewport.mjs <local npm archives>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local npm archives');
const scratch = mkdtempSync(join(tmpdir(), 'java-stock-viewport-'));
const emit = row => console.log(JSON.stringify(row));
const units = text => Array.from({length: text.length}, (_, i) => text.charCodeAt(i));
const now = () => 4_000_000;
const idle = new Map();
let ticket = 0;
const saved = [Date.now, globalThis.setTimeout, globalThis.requestIdleCallback, globalThis.cancelIdleCallback];
globalThis.requestIdleCallback = fn => (idle.set(++ticket, fn), ticket);
globalThis.cancelIdleCallback = id => idle.delete(id);

function fingerprint(tree) {
    const rows = [];
    let depth = 0, hash = 0xcbf29ce484222325n;
    tree.iterate({enter(n) { rows.push([depth++, n.type.id, n.name, n.from, n.to]); }, leave() { depth--; }});
    for (const byte of Buffer.from(JSON.stringify(rows)))
        hash = BigInt.asUintN(64, (hash ^ BigInt(byte)) * 0x100000001b3n);
    return [rows.length, hash.toString(16).padStart(16, '0')];
}
function* children(tree) {
    for (const child of tree.children ?? []) {
        yield child;
        yield* children(child);
    }
}
function timed(fn) {
    let calls = 0;
    Date.now = () => now() + (++calls > 130 ? 21 : 0);
    try { return fn(); } finally { Date.now = now; }
}

try {
    const {load, pins, installed} = pinnedModules(resolve(process.argv[2]), scratch, {offline: true});
    const {java, javaLanguage} = await load('@codemirror/lang-java');
    const {EditorState, Text} = await load('@codemirror/state');
    const {Language, defineLanguageFacet, ensureSyntaxTree, languageDataProp,
        syntaxParserRunning, syntaxTree, syntaxTreeAvailable} = await load('@codemirror/language');
    assert.equal(pins.get('@codemirror/lang-java').version, '6.0.2');
    assert.equal(pins.get('@lezer/java').version, '1.2.1');
    emit({pins: [...installed.keys()].sort().map(name => [name, pins.get(name).version, pins.get(name).integrity])});
    Date.now = now;
    globalThis.setTimeout = fn => (fn(), 0);
    const linePolicy = EditorState.lineSeparator.of('::');
    const context = state => state.field(Language.state).context;
    const prefix = state => [context(state).treeLen, syntaxTree(state).length];
    for (const top of ['Program', 'ClassContent']) {
        const output = (step, data) => emit({top, step, ...data});
        const base = java();
        const stock = base.language.configure({top});
        const alternate = defineLanguageFacet({probe: 'alternate'});
        const language = stock.configure({props: [languageDataProp.add(type => type.name === top ? alternate : undefined)]});
        const parser = language.parser;
        const head = ['/*😀\rcontent\nraw', 'stored*/'];
        const member = 'int x = 0;';
        const repeat = top === 'Program' ? `class C { ${member} }` : member;
        const tail = repeat.replace('x', 'tail');
        const count = 600, viewport = {from: 0, to: 4200};
        const doc = Text.of([...head, ...Array(count).fill(repeat), tail]);
        const source = doc.toString(), split = source.indexOf('😀') + 1, late = source.lastIndexOf('tail');
        const create = (doc, ...extra) => EditorState.create({doc, extensions: [linePolicy, language, base.support, ...extra]});
        const snapshot = state => ({prefix: prefix(state), nodes: fingerprint(syntaxTree(state)),
            root: syntaxTree(state).type.name, data: state.languageDataAt('probe', split),
            stockActive: javaLanguage.isActiveAt(state, split), done: syntaxTreeAvailable(state)});
        output('input', {head: head.map(units), repeat: units(repeat), tail: units(tail), count, split, late,
            viewport: viewport.to, line2: [doc.line(2).from, doc.line(2).to]});
        const initial = create(doc), published = syntaxTree(initial);
        output('initial', snapshot(initial));
        const installedStock = EditorState.create({doc, extensions: [linePolicy, stock, base.support]});
        output('stock facet', {...snapshot(installedStock),
            comments: installedStock.languageDataAt('commentTokens', split).map(value => value.line)});
        output('initial timeout', snapshot(timed(() => create(doc))));

        // Replace only the low surrogate; the edit keeps a valid pair.
        const edit = {from: split, to: split + 1, insert: '\ude01'};
        output('edit unexpired', snapshot(initial.update({changes: edit}).state));
        output('edit timeout', snapshot(timed(() => initial.update({changes: edit}).state)));
        let candidate, suppressEffect = true;
        const filter = EditorState.transactionFilter.of(tr => {
            if (tr.effects.some(effect => effect.is(Language.setState)) && suppressEffect) return [];
            if (!tr.docChanged) return tr;
            candidate = snapshot(tr.state);
            assert.equal(tr.newDoc.sliceString(split, split + 1), '\ude02');
            return {changes: edit};
        });
        const filtered = create(doc, filter);
        const edited = timed(() => filtered.update({changes: {...edit, insert: '\ude02'}}).state);
        assert.equal(edited.doc.sliceString(split, split + 1), '\ude01');
        output('filtered edit', {candidate, accepted: snapshot(edited)});
        const view = {
            state: edited, viewport, hasFocus: true,
            plugin(plugin) { return this.worker ??= plugin.create(this); },
            dispatch(spec) {
                const tr = this.state.update(spec);
                this.state = tr.state;
                this.effects = tr.effects.length;
                this.worker.update({view: this, docChanged: tr.docChanged, selectionSet: !!tr.selection});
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
        assert.equal(view.effects, 0);
        // The pin's field adopts the mutable context even after the effect was stripped.
        assert.notEqual(syntaxTree(view.state), syntaxTree(edited));
        output('filtered idle', snapshot(view.state));
        suppressEffect = false;
        wake();
        output('idle EOF', snapshot(view.state));
        assert(syntaxTreeAvailable(view.state) && !syntaxParserRunning(view));
        assert.equal(syntaxTree(initial), published);
        const full = view.state, tailEdit = {from: late, to: late + 4, insert: 'renamed'};
        const bootstrapOnly = create(full.doc);
        context(bootstrapOnly).updateViewport({from: 0, to: full.doc.length});
        const fullEdit = timed(() => full.update({changes: tailEdit, filter: false}).state);
        const bootstrapEdit = timed(() => bootstrapOnly.update({changes: tailEdit}).state);
        assert.equal(fullEdit.doc.toString(), bootstrapEdit.doc.toString());
        const prior = new Set(children(syntaxTree(full)));
        output('fragments', {bootstrapOnly: prefix(bootstrapEdit), full: prefix(fullEdit),
            shared: [...children(syntaxTree(fullEdit))].some(child => prior.has(child)),
            freshEOF: fingerprint(parser.parse(bootstrapEdit.doc.toString()))});
        view.worker.destroy();

        const manual = create(edited.doc), old = syntaxTree(manual);
        const ready = ensureSyntaxTree(manual, manual.doc.length);
        assert(ready && syntaxTree(manual) === old && syntaxTreeAvailable(manual));
        assert.equal(syntaxTree(manual.update({}).state), ready);
        output('manual', {privateLength: ready.length, publishedLength: old.length});

        const short = Text.of([...head, repeat]), strict = language.configure({strict: true});
        const valid = EditorState.create({doc: short, extensions: [linePolicy, strict]});
        const badAt = short.line(3).from;
        let offset;
        const badUnit = 0xd800;
        assert.throws(() => valid.update({changes: {from: badAt, insert: String.fromCharCode(badUnit)}}).state, error => {
            const match = /^No parse at (\d+)$/.exec(error.message);
            assert(match, error.message);
            offset = Number(match[1]);
            return error instanceof SyntaxError;
        });
        output('strict', {badAt, badUnit, offset, valid: snapshot(valid)});
    }
} finally {
    [Date.now, globalThis.setTimeout, globalThis.requestIdleCallback, globalThis.cancelIdleCallback] = saved;
    rmSync(scratch, {recursive: true, force: true});
}
