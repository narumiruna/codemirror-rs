// node crates/languages/tests/fixtures/rust_stock_viewport.mjs <local npm archives>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide the local npm archives');
const dir = mkdtempSync(join(tmpdir(), 'rust-stock-viewport-'));
const emit = (step, data) => console.log(JSON.stringify({step, ...data}));
const units = text => text.split('').map(unit => unit.charCodeAt(0));
const now = () => 4_000_000;
const idle = new Map();
let ticket = 0;
const saved = [Date.now, globalThis.setTimeout, globalThis.requestIdleCallback, globalThis.cancelIdleCallback];
globalThis.requestIdleCallback = fn => (idle.set(++ticket, fn), ticket);
globalThis.cancelIdleCallback = id => idle.delete(id);

function rows(tree) {
    const out = [];
    let depth = 0;
    tree.iterate({enter(n) { out.push([depth++, n.type.id, n.name, n.from, n.to]); }, leave() { depth--; }});
    return out;
}
function fingerprint(tree) {
    const all = rows(tree);
    let hash = 0xcbf29ce484222325n;
    for (const byte of Buffer.from(JSON.stringify(all)))
        hash = BigInt.asUintN(64, (hash ^ BigInt(byte)) * 0x100000001b3n);
    return [all.length, hash.toString(16).padStart(16, '0')];
}
function* children(tree) {
    for (const child of tree.children ?? []) {
        yield child;
        yield* children(child);
    }
}
function timed(fn, expireAfter = 130) {
    let calls = 0;
    const previous = Date.now;
    Date.now = () => now() + (++calls > expireAfter ? 21 : 0);
    try { return fn(); } finally { Date.now = previous; }
}

try {
    const {load, pins, installed} = pinnedModules(resolve(process.argv[2]), dir, {offline: true});
    const {rust, rustLanguage} = await load('@codemirror/lang-rust');
    const {parser: bare} = await load('@lezer/rust');
    const {EditorState, Text} = await load('@codemirror/state');
    const {Language, defineLanguageFacet, ensureSyntaxTree, foldable, getIndentation, languageDataProp,
        matchBrackets, syntaxParserRunning, syntaxTree, syntaxTreeAvailable} = await load('@codemirror/language');
    assert.equal(pins.get('@codemirror/lang-rust').version, '6.0.2');
    assert.equal(pins.get('@lezer/rust').version, '1.0.3');
    emit('pins', {packages: [...installed.keys()].sort().map(name => [name, pins.get(name).version, pins.get(name).integrity])});
    Date.now = now;
    globalThis.setTimeout = fn => (fn(), 0);

    const head = ['/*\ud800😀\rcontent\n/* nested */ raw', 'stored*/', 'fn probe<T>() {',
        '  let both = |x| x || false;', '  if ready && ready { 3.4e+5f64; }'];
    const rawStart = '  let raw = br##"before \udc00 ', rawEnd = ' 😀 #"##;';
    const fill = 2_950, repeat = 'fn row() {}', tail = 'fn tail() {}', count = 540;
    const viewport = {from: 0, to: 4200};
    const prologue = [...head, rawStart + 'z'.repeat(fill) + rawEnd, '}'];
    const doc = Text.of([...prologue, ...Array(count).fill(repeat), tail]);
    const source = doc.toString();
    const split = source.indexOf('😀') + 1, op = source.indexOf('&&'), late = source.lastIndexOf('tail');
    assert.equal(source.charCodeAt(split), 0xde00);
    const body = doc.line(3), indentAt = doc.line(4).from, bracketAt = source.indexOf('(', body.from);
    const linePolicy = EditorState.lineSeparator.of('::');
    const support = rust();
    const alternate = defineLanguageFacet({probe: 'alternate'});
    const language = rustLanguage.configure({props: [languageDataProp.add(type => type.isTop ? alternate : undefined)]});
    const create = (doc, ...extra) => EditorState.create({doc, extensions: [linePolicy, language, support.support, ...extra]});
    const context = state => state.field(Language.state).context;
    const prefix = state => [context(state).treeLen, syntaxTree(state).length];
    const range = r => r ? [r.from, r.to] : null;
    const snapshot = state => {
        const tree = syntaxTree(state), bracket = matchBrackets(state, bracketAt, 1);
        return {prefix: prefix(state), nodes: fingerprint(tree), root: tree.type.name,
            data: state.languageDataAt('probe', split), stockActive: rustLanguage.isActiveAt(state, split),
            done: syntaxTreeAvailable(state), indent: getIndentation(state, indentAt),
            fold: range(foldable(state, body.from, body.to)),
            bracket: bracket ? [range(bracket.start), range(bracket.end), bracket.matched] : null};
    };
    emit('input', {head: head.map(units), rawStart: units(rawStart), rawEnd: units(rawEnd),
        fill, repeat: units(repeat), tail: units(tail), count, split, op, late, viewport: viewport.to,
        line2: [doc.line(2).from, doc.line(2).to], body: [body.from, body.to], indentAt, bracketAt});
    const initial = create(doc), published = syntaxTree(initial);
    assert(prefix(initial)[1] > prefix(initial)[0], 'raw literal must overrun the bootstrap cutoff');
    assert.deepEqual(rows(bare.parse(source)), rows(language.parser.parse(source)));
    emit('initial', snapshot(initial));
    emit('contextual rows', {rows: rows(published).filter(([, , name]) => [
        'TypeParamList', 'TypeParameter', '|', 'LogicOp', 'Float', 'RawString', 'BlockComment',
    ].includes(name))});
    const stock = EditorState.create({doc, extensions: [linePolicy, support]});
    emit('stock facet', {...snapshot(stock), comments: stock.languageDataAt('commentTokens', split).map(tokens => tokens.line)});
    emit('initial timeout', snapshot(timed(() => create(doc), 25)));

    // The filter inspects the proposed tree with ||, then accepts only a low-surrogate edit.
    const edit = {from: split, to: split + 1, insert: '\ude01'};
    const proposal = [{...edit, insert: '\ude02'}, {from: op, to: op + 2, insert: '||'}];
    const withViewport = create(doc);
    context(withViewport).updateViewport(viewport);
    emit('edit unexpired', snapshot(withViewport.update({changes: edit}).state));
    emit('edit timeout', snapshot(timed(() => withViewport.update({changes: edit}).state)));
    let candidate, suppressEffect = true;
    const filter = EditorState.transactionFilter.of(tr => {
        if (tr.effects.some(effect => effect.is(Language.setState)) && suppressEffect) return [];
        if (!tr.docChanged) return tr;
        candidate = timed(() => snapshot(tr.state));
        assert.equal(tr.newDoc.sliceString(op, op + 2), '||');
        return {changes: edit};
    });
    const filtered = create(doc, filter);
    context(filtered).updateViewport(viewport);
    const edited = timed(() => filtered.update({changes: proposal}).state);
    assert.equal(edited.doc.sliceString(split, split + 1), '\ude01');
    assert.equal(edited.doc.sliceString(op, op + 2), '&&');
    emit('filtered edit', {candidate, accepted: snapshot(edited)});

    // Probe the pin at the native quota's cutoff, independently of the 20 ms policy.
    const quotaCutoff = 3190;
    const cutoff = doc => {
        const state = create(doc);
        assert(ensureSyntaxTree(state, quotaCutoff));
        return snapshot(state.update({}).state);
    };
    const proposed = initial.update({changes: proposal}).newDoc;
    emit('edit quota cutoff', {candidate: cutoff(proposed), accepted: cutoff(edited.doc)});

    // Run the real pinned ViewPlugin with only the view fields it reads.
    const viewOf = state => ({
        state, viewport, hasFocus: true,
        plugin(plugin) { this.parsePlugin = plugin; return this.worker ??= plugin.create(this); },
        dispatch(spec) {
            const tr = this.state.update(spec);
            this.state = tr.state;
            this.effects = tr.effects.length;
            this.worker.update({view: this, docChanged: tr.docChanged, selectionSet: !!tr.selection});
        },
    });
    const view = viewOf(edited);
    function wake() {
        assert.equal(idle.size, 1);
        const [[id, fn]] = idle;
        idle.delete(id);
        fn({timeRemaining: () => 100});
    }
    assert(syntaxParserRunning(view));
    wake();
    assert.equal(view.effects, 0);
    assert.notEqual(syntaxTree(view.state), syntaxTree(edited));
    emit('filtered idle', snapshot(view.state));
    suppressEffect = false;
    wake();
    emit('idle EOF', snapshot(view.state));
    assert(syntaxTreeAvailable(view.state) && !syntaxParserRunning(view));
    assert.equal(syntaxTree(initial), published);
    view.worker.destroy();

    const full = view.state, tailEdit = {from: late, to: late + 4, insert: 'renamed'};
    const bootstrap = create(full.doc);
    context(bootstrap).updateViewport({from: 0, to: full.doc.length});
    const fullEdit = timed(() => full.update({changes: tailEdit, filter: false}).state);
    const bootstrapEdit = timed(() => bootstrap.update({changes: tailEdit}).state);
    assert.equal(fullEdit.doc.toString(), bootstrapEdit.doc.toString());
    const roundStops = before => {
        const tr = before.update({changes:tailEdit, filter:false});
        const partial = context(before).changes(tr.changes,tr.state).startParse();
        const stops = [];
        for (let n=1; n<=131; n++) {
            assert.equal(partial.advance(), null);
            if (n>=128) stops.push(partial.parsedPos);
        }
        return stops;
    };
    const prior = new Set(children(syntaxTree(full)));
    emit('fragments', {bootstrap: prefix(bootstrapEdit), full: prefix(fullEdit),
        bootstrapRounds:roundStops(bootstrap), fullRounds:roundStops(full),
        shared: [...children(syntaxTree(fullEdit))].some(child => prior.has(child)),
        freshEOF: fingerprint(language.parser.parse(fullEdit.doc.toString()))});

    // No timeout: compare the same stage on both implementations, regardless
    // of how many live rounds fit in the separately tested clock budget.
    let physical = create(doc), previous = [];
    for (const [step, change] of [
        ['initial', null], ['EOF', null], ['rename', tailEdit],
        ['shift', {from: 0, insert: '// hello🦀\n'}],
        ['open', {from: body.from + '// hello🦀\n'.length + 10, to: body.from + '// hello🦀\n'.length + 11}],
        ['restore', {from: body.from + '// hello🦀\n'.length + 10, insert: '>'}],
    ]) {
        if (step === 'open') assert.equal(physical.doc.sliceString(change.from, change.to), '>');
        if (change) physical = physical.update({changes:change}).state;
        if (step === 'EOF') {
            assert(ensureSyntaxTree(physical, physical.doc.length, Infinity));
            physical = physical.update({}).state;
        }
        const shapes = [], shared = [], objects = [];
        function visit(t, at, depth) {
            const term = t.children ? t.type.id : -1;
            let hash = 0;
            if (term < 0) {
                hash = 2166136261;
                for (const w of t.buffer) hash = Math.imul(hash ^ w, 16777619) >>> 0;
            }
            const prior = previous.indexOf(t);
            if (prior >= 0) shared.push([objects.length,prior]);
            shapes.push([depth,term,at,at+t.length,hash]); objects.push(t);
            t.children?.forEach((child,i) => visit(child,at+t.positions[i],depth+1));
        }
        const tree = syntaxTree(physical);
        visit(tree,0,0);
        if (step === 'open') assert(rows(tree).some(r => r[2] === '⚠'));
        if (['open','restore'].includes(step)) assert(shared.length > 0);
        emit('physical '+step, {prefix:prefix(physical), named:fingerprint(tree), shapes, shared});
        previous = objects;
    }
    const pressure = viewOf(create(edited.doc));
    assert(syntaxParserRunning(pressure));
    let samples = 0;
    Date.now = () => now() + (++samples > 131 ? 3000 : 0);
    try { wake(); } finally { Date.now = now; }
    assert(pressure.effects > 0);
    const exhausted = snapshot(pressure.state);
    assert(exhausted.prefix[0] > 3000 && exhausted.prefix[0] < viewport.to);
    // A queued wake can remain after publication; the spent pool admits no work.
    if (syntaxParserRunning(pressure)) {
        Date.now = () => now() + 3000;
        try { wake(); } finally { Date.now = now; }
    }
    assert(!syntaxParserRunning(pressure));
    emit('exhausted', exhausted);
    pressure.worker.destroy();

    const aheadStart = 'const BIG: &str = r#"', aheadFill = 100_000, aheadEnd = '"#;';
    const longDoc = Text.of([...doc.toJSON(), aheadStart + 'z'.repeat(aheadFill) + aheadEnd]);
    const long = viewOf(create(longDoc));
    assert(syntaxParserRunning(long));
    wake();
    const visible = snapshot(long.state);
    wake();
    const ahead = snapshot(long.state);
    // The synchronous update from dispatch can request an extra wake. It does no work at the ceiling.
    if (syntaxParserRunning(long)) wake();
    assert(!syntaxParserRunning(long));
    assert.equal(ahead.prefix[0], viewport.to + 100_000);
    // Focus schedules a wake even with an unchanged viewport at the parse-ahead
    // ceiling. The wake performs no parse and does not dispatch a new state.
    const beforeFocus = long.state;
    long.parsePlugin.domEventHandlers.focus.call(long.worker);
    const focusWake = syntaxParserRunning(long);
    wake();
    assert.equal(long.state, beforeFocus);
    assert(!syntaxParserRunning(long));
    const nearEOF = longDoc.length - 1;
    long.viewport = {from: nearEOF - 20, to: nearEOF};
    long.worker.update({view: long, docChanged: false, selectionSet: false});
    wake();
    assert(syntaxTreeAvailable(long.state) && !syntaxParserRunning(long));
    emit('parse ahead', {start: units(aheadStart), fill: aheadFill, end: units(aheadEnd), nearEOF,
        visible, ahead, focusWake, done: snapshot(long.state)});
    long.worker.destroy();

    const manual = create(edited.doc), old = syntaxTree(manual);
    const ready = ensureSyntaxTree(manual, manual.doc.length);
    assert(ready && syntaxTree(manual) === old && syntaxTreeAvailable(manual));
    assert.equal(syntaxTree(manual.update({}).state), ready);
    emit('private', {ready: ready.length, published: old.length});

    const strictHead = [...head];
    strictHead[0] = strictHead[0].replace('\ud800', 'x').replace('/* nested */', '            ');
    const contextual = 'fn f() { let b = left && right; let r = &&b; let c = || 1; let x = f::<Vec<u8>>(); let n = 0..3; }';
    const contextualDoc = Text.of([contextual]);
    const contextualState = create(contextualDoc);
    assert(syntaxTreeAvailable(contextualState));
    const contextualRows = rows(syntaxTree(contextualState));
    assert.deepEqual(contextualRows, rows(bare.parse(contextual)));
    assert(contextualRows.some(row => row[2] === 'LogicOp' && contextual.slice(row[3], row[4]) === '&&'));
    assert.equal(contextualRows.filter(row => row[2] === 'ReferenceExpression').length, 2);
    emit('contextual EOF', {units: units(contextual), rows: contextualRows});

    const short = Text.of([...strictHead, '}']);
    const strict = language.configure({strict: true});
    const valid = EditorState.create({doc: short, extensions: [linePolicy, strict]});
    const badAt = short.line(3).from, badUnit = 0xd800;
    let offset;
    assert.throws(() => valid.update({changes: {from: badAt, insert: String.fromCharCode(badUnit)}}).state, error => {
        const match = /^No parse at (\d+)$/.exec(error.message);
        assert(match, error.message);
        offset = Number(match[1]);
        return error instanceof SyntaxError;
    });
    emit('strict', {lines: short.toJSON().map(units), badAt, badUnit, offset, valid: snapshot(valid)});
} finally {
    [Date.now, globalThis.setTimeout, globalThis.requestIdleCallback, globalThis.cancelIdleCallback] = saved;
    rmSync(dir, {recursive: true, force: true});
}
