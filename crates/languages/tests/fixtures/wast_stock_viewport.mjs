// node crates/languages/tests/fixtures/wast_stock_viewport.mjs <offline archive root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide the local npm archives');
const dir = mkdtempSync(join(tmpdir(), 'wast-stock-viewport-'));
const emit = (step, data) => console.log(JSON.stringify({step, ...data}));
const units = text => text.split('').map(unit => unit.charCodeAt(0));
const range = value => value ? [value.from, value.to] : null;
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
function timed(fn, expireAfter) {
    let calls = 0;
    const previous = Date.now;
    Date.now = () => now() + (++calls > expireAfter ? 21 : 0);
    try { return fn(); } finally { Date.now = previous; }
}

try {
    const {load, pins, installed} = pinnedModules(resolve(process.argv[2]), dir, {offline: true});
    const {wast, wastLanguage} = await load('@codemirror/lang-wast');
    const {EditorState, Text} = await load('@codemirror/state');
    const {Language, ParseContext, defineLanguageFacet, ensureSyntaxTree, foldable, getIndentation,
        matchBrackets, sublanguageProp, syntaxParserRunning, syntaxTree, syntaxTreeAvailable} = await load('@codemirror/language');
    assert.equal(pins.get('@codemirror/lang-wast').version, '6.0.2');
    assert(!pins.has('@lezer/wast')); // Use the parser bundled in lang-wast.
    assert.equal(wast().language.parser, wastLanguage.parser);
    emit('pins', {packages: [...installed.keys()].sort().map(name => [name, pins.get(name).version, pins.get(name).integrity])});
    Date.now = now;
    globalThis.setTimeout = fn => (fn(), 0);

    for (const [step, before, n] of [['long string miss', '', 2048],
        ['nested errors then string miss', '(@'.repeat(664) + ' ', 1056]]) {
        const source = before + '"\\'.repeat(n);
        const parse = wastLanguage.parser.startParse(source);
        parse.stopAt(3000);
        let stage;
        while (!(stage = parse.advance())) {}
        const cold = EditorState.create({doc: source, extensions: wastLanguage});
        const edited = EditorState.create({doc: '()', extensions: wastLanguage}).update({
            changes: {from: 0, to: 2, insert: source}
        }).state;
        emit(step, {at3000: fingerprint(stage), eof: fingerprint(wastLanguage.parser.parse(source)),
            cold: fingerprint(syntaxTree(cold)), edited: fingerprint(syntaxTree(edited))});
    }

    // Stored CR and LF content, two kinds of lone surrogate, and an overrun
    // block comment. The second opener is content: WAST comments do not nest.
    const head = [';; heading 😀\r', '(module', '  (func $f (export "😀\\\ud800\\\udc00 name")',
        '    (result i32)', '    i32.const 7))'];
    const blockStart = '(; first (; not nested \rcontent\n', blockEnd = ' ;)';
    const fill = 3000, repeat = '(module $r)', tail = '(module $late)', count = 540;
    const viewport = {from: 0, to: 4200};
    const astralAt = 2999 - head.join('\n').length - 1 - blockStart.length;
    const prologue = [...head, blockStart + 'z'.repeat(astralAt) + '😀' + 'z'.repeat(fill - astralAt - 2) + blockEnd];
    const doc = Text.of([...prologue, ...Array(count).fill(repeat), tail]);
    const source = doc.toString();
    const headAt = source.indexOf('"'), split = source.indexOf('😀', headAt) + 1;
    const typeAt = source.indexOf('i32)'), late = source.lastIndexOf('late');
    const body = doc.line(2), indentAt = doc.line(3).from;
    assert.equal(source.charCodeAt(split), 0xde00);
    assert.equal(source.charCodeAt(3000), 0xde00);
    const sub = defineLanguageFacet({scope: 'string'});
    const props = [sublanguageProp.add({Module: [{type: 'extend', facet: sub, test: n => n.name === 'String'}]})];
    const language = wastLanguage.configure({props});
    const createWith = (language, doc, ...extra) => EditorState.create({doc, selection: {anchor: headAt}, extensions: [
        EditorState.lineSeparator.of('::'), language, wastLanguage.data.of({scope: 'base'}), ...extra,
    ]});
    const create = (doc, ...extra) => createWith(language, doc, ...extra);
    const context = state => state.field(Language.state).context;
    const prefix = state => [context(state).treeLen, syntaxTree(state).length];
    const snapshot = state => {
        const tree = syntaxTree(state), bracket = matchBrackets(state, body.from, 1);
        return {prefix: prefix(state), nodes: fingerprint(tree), done: syntaxTreeAvailable(state),
            data: [-1, 1].map(side => state.languageDataAt('scope', headAt, side)),
            indent: getIndentation(state, indentAt), fold: range(foldable(state, body.from, body.to)),
            bracket: bracket ? [range(bracket.start), range(bracket.end), bracket.matched] : null};
    };
    emit('input', {head: head.map(units), blockStart: units(blockStart), blockEnd: units(blockEnd),
        fill, astralAt, repeat: units(repeat), tail: units(tail), count, split, typeAt, late, headAt, indentAt,
        body: [body.from, body.to], viewport: viewport.to});
    const initial = create(doc), published = syntaxTree(initial);
    assert.deepEqual(prefix(initial), [3000, doc.line(6).to]);
    emit('initial', snapshot(initial));
    emit('token rows', {rows: rows(published).filter(row => ['BlockComment', 'String', 'LineComment', 'Type'].includes(row[2]))});
    const timeout = snapshot(timed(() => create(doc), 9));
    assert(timeout.prefix[0] < 3000);
    emit('initial timeout', timeout);

    // The filter first reads the proposed state, then accepts only the surrogate edit.
    const edit = {from: split, to: split + 1, insert: '\ude01'};
    const changedSource = source.slice(0, split) + edit.insert + source.slice(split + 1);
    const oneRound = language.parser.startParse(changedSource);
    const stop = oneRound.parsedPos;
    oneRound.stopAt(stop);
    let oneTree;
    while (!(oneTree = oneRound.advance())) {}
    emit('first stopping token', {prefix:[stop, oneTree.length], nodes:fingerprint(oneTree)});
    const proposal = [{...edit, insert: '\ude02'}, {from: typeAt, to: typeAt + 3, insert: 'i3z'}];
    let candidate, suppressed = 0;
    const filter = EditorState.transactionFilter.of(tr => {
        if (tr.effects.some(effect => effect.is(Language.setState)) && !tr.docChanged) {
            suppressed++;
            return [];
        }
        if (!tr.docChanged) return tr;
        candidate = timed(() => snapshot(tr.state), 130);
        assert.equal(tr.newDoc.sliceString(typeAt, typeAt + 3), 'i3z');
        return {changes: edit};
    });
    const filtered = create(doc, filter);
    context(filtered).updateViewport(viewport);
    const edited = timed(() => filtered.update({changes: proposal}).state, 130);
    assert.equal(edited.doc.sliceString(split, split + 1), '\ude01');
    assert.equal(edited.doc.sliceString(typeAt, typeAt + 3), 'i32');
    const accepted = snapshot(edited);
    const unbounded = create(doc);
    context(unbounded).updateViewport(viewport);
    const unexpired = snapshot(unbounded.update({changes: edit}).state);
    assert.deepEqual(unexpired.prefix.slice(0, 1), [viewport.to]);
    emit('filtered edit', {candidate, accepted, unexpired});

    // Equal cutoff is independent of the pin's wall-clock budget. Use a
    // fresh pinned ParseContext to avoid stock bootstrap fragments.
    const atCutoff = (doc, cutoff) => {
        const stock = create(doc);
        const cx = ParseContext.create(language.parser, stock, viewport);
        const empty = stock.update({effects: Language.setState.of(new (stock.field(Language.state).constructor)(cx))}).state;
        assert(ensureSyntaxTree(empty, cutoff));
        return snapshot(empty.update({effects: Language.setState.of(new (stock.field(Language.state).constructor)(cx))}).state);
    };
    const proposedDoc = initial.update({changes: proposal}).newDoc;
    const editCutoff = 3307; // Native coverage after the test's 130 live rounds.
    emit('equal edit cutoff', {candidate: atCutoff(proposedDoc, editCutoff), accepted: atCutoff(edited.doc, editCutoff)});

    // Execute the real pinned worker with a state-only view and fake time.
    // There is no DOM, editor renderer, browser process, or document evaluation.
    const viewOf = (state, viewport) => ({
        state, viewport, hasFocus: true,
        plugin(plugin) { return this.worker ??= plugin.create(this); },
        dispatch(spec) {
            const tr = this.state.update(spec);
            this.state = tr.state;
            this.effects = tr.effects.length;
            this.worker.update({view: this, docChanged: tr.docChanged, selectionSet: !!tr.selection});
        },
    });
    function wake() {
        assert.equal(idle.size, 1);
        const [[id, fn]] = idle;
        idle.delete(id);
        fn({timeRemaining: () => 100});
    }
    const view = viewOf(edited, viewport);
    assert(syntaxParserRunning(view));
    wake();
    assert.equal(view.effects, 0);
    assert.equal(suppressed, 1);
    assert.notEqual(syntaxTree(view.state), syntaxTree(edited));
    emit('filtered idle', snapshot(view.state));
    wake();
    assert(syntaxTreeAvailable(view.state) && !syntaxParserRunning(view));
    emit('idle EOF', snapshot(view.state));
    assert.equal(syntaxTree(initial), published);
    view.worker.destroy();

    const pressure = viewOf(create(doc), viewport);
    assert(syntaxParserRunning(pressure));
    let samples = 0;
    Date.now = () => now() + (++samples > 131 ? 3000 : 0);
    try { wake(); } finally { Date.now = now; }
    assert(pressure.effects > 0);
    const exhausted = snapshot(pressure.state);
    assert(exhausted.prefix[0] > 3000 && exhausted.prefix[0] < viewport.to);
    if (syntaxParserRunning(pressure)) {
        Date.now = () => now() + 3000;
        try { wake(); } finally { Date.now = now; }
    }
    assert(!syntaxParserRunning(pressure));
    emit('exhausted', exhausted);
    // With the bootstrap frontier retained, 130 native rounds reach 3387.
    emit('equal exhausted cutoff', atCutoff(doc, 3387));
    pressure.worker.destroy();

    const longFill = 100_000;
    const longDoc = Text.of([...doc.toJSON(), '(;' + 'z'.repeat(longFill) + ';)']);
    const long = viewOf(create(longDoc), viewport);
    assert(syntaxParserRunning(long));
    wake();
    const visible = snapshot(long.state);
    wake();
    const ahead = snapshot(long.state);
    assert.equal(ahead.prefix[0], viewport.to + 100_000);
    assert(ahead.prefix[1] > ahead.prefix[0]);
    if (syntaxParserRunning(long)) wake();
    assert(!syntaxParserRunning(long));
    const near = longDoc.length - 1;
    long.viewport = {from: near - 20, to: near};
    long.worker.update({view: long, docChanged: false, selectionSet: false});
    wake();
    assert(syntaxTreeAvailable(long.state));
    emit('parse ahead', {longFill, near, visible, ahead, done: snapshot(long.state)});
    long.worker.destroy();

    // The memoized native miss observes EOF even before the parser gets there.
    const failed = '(;'.repeat(64) + '$tail';
    const repaired = failed + ' ;)';
    emit('memo', {units: units(failed), failed: fingerprint(language.parser.parse(failed)),
        repaired: fingerprint(language.parser.parse(repaired)), suffix: units(' ;)')});
    const tailChange = {from: late, to: late + 4, insert: 'renamed'};
    const geometry = create(doc);
    const oldTree = syntaxTree(geometry);
    const initialEdit = snapshot(geometry.update({changes: tailChange}).state);
    context(geometry).updateViewport(viewport);
    const reportedEdit = snapshot(geometry.update({changes: tailChange}).state);
    const shiftedEdit = snapshot(geometry.update({changes: {from: 2200, insert: 'xyz'}}).state);
    assert.equal(initialEdit.prefix[0], 3000);
    assert.equal(reportedEdit.prefix[0], viewport.to);
    assert.equal(shiftedEdit.prefix[0], viewport.to + 3);
    assert.equal(syntaxTree(geometry), oldTree);
    emit('mapped edits', {initialEdit, reportedEdit, shiftedEdit});
    const tailEdit = initial.update({changes: tailChange}).newDoc;
    const seenEdit = initial.update({changes: {from: 3001, to: 3002, insert: 'x'}}).newDoc;
    emit('rebind EOF', {late: fingerprint(language.parser.parse(tailEdit.toString())),
        seen: fingerprint(language.parser.parse(seenEdit.toString()))});

    const repeatedMiss = Text.of([...doc.toJSON(), '"\\'.repeat(2048)]);
    const repeatedMissTree = language.parser.parse(repeatedMiss.toString());
    emit('resumed string miss', {eof: fingerprint(repeatedMissTree)});
    const strict = language.configure({strict: true});
    const short = Text.of(prologue), badAt = body.from;
    const valid = createWith(strict, short);
    function strictError(run) {
        let offset;
        assert.throws(run, error => {
            const match = /^No parse at (\d+)$/.exec(error.message);
            assert(match, error.message);
            offset = Number(match[1]);
            return error instanceof SyntaxError;
        });
        return offset;
    }
    const badDoc = short.replace(badAt, badAt, Text.of([')']));
    const offset = strictError(() => valid.update({changes: {from: badAt, insert: ')'}}).state);
    assert.equal(offset, strictError(() => createWith(strict, badDoc)));
    emit('strict', {badAt, offset, valid: snapshot(valid)});
} finally {
    [Date.now, globalThis.setTimeout, globalThis.requestIdleCallback, globalThis.cancelIdleCallback] = saved;
    rmSync(dir, {recursive: true, force: true});
}
