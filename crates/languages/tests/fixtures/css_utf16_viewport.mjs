// node crates/languages/tests/fixtures/css_utf16_viewport.mjs <local npm archives>
import assert from 'node:assert/strict';
import {stoppedTree} from './stylesheet_cutoff.mjs';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local npm archives');
const scratch = mkdtempSync(join(tmpdir(), 'css-utf16-viewport-'));
const emit = row => console.log(JSON.stringify(row));
const units = text => Array.from({length: text.length}, (_, i) => text.charCodeAt(i));
const span = value => value ? [value.from, value.to] : null;
const fixedTime = () => 4_000_000;
const idle = new Map();
let nextIdle = 0;
globalThis.requestIdleCallback = callback => (idle.set(++nextIdle, callback), nextIdle);
globalThis.cancelIdleCallback = id => idle.delete(id);

try {
    const {installed, load, pins} = pinnedModules(resolve(process.argv[2]), scratch, {offline: true});
    const {css: support, cssLanguage: stock, cssCompletionSource} = await load('@codemirror/lang-css');
    const {EditorState, Text} = await load('@codemirror/state');
    const {selectParentSyntax} = await load('@codemirror/commands');
    const {Language, defineLanguageFacet, foldable, getIndentation, languageDataProp, matchBrackets,
        syntaxParserRunning, syntaxTree, syntaxTreeAvailable} = await load('@codemirror/language');
    const {CompletionContext} = await load('@codemirror/autocomplete');
    const {highlightTree, tags} = await load('@lezer/highlight');
    const {NodeProp} = await load('@lezer/common');
    const marker = new NodeProp(), alternate = defineLanguageFacet({probe: 'alternate'});
    const tagNames = new Map(Object.entries(tags).map(([name, tag]) => [tag, name]));
    tagNames.set(tags.constant(tags.className), 'className.constant');
    const rows = tree => {
        const result = [];
        let depth = 0;
        tree.iterate({
            enter(node) {
                result.push([depth++, node.type.id, node.name, node.from, node.to, node.type.prop(marker) ?? null]);
            },
            leave() { depth--; },
        });
        return result;
    };
    // Fingerprint all visible rows without copying thousands of repeated rules into the fixture.
    function fingerprint(rows) {
        let hash = 0xcbf29ce484222325n;
        for (const byte of Buffer.from(JSON.stringify(rows))) {
            hash = BigInt.asUintN(64, (hash ^ BigInt(byte)) * 0x100000001b3n);
        }
        return [rows.length, hash.toString(16).padStart(16, '0')];
    }
    emit({pins: [...installed.keys()].sort().map(name => {
        const {version, integrity} = pins.get(name);
        return [name, version, integrity];
    })});

    // Text.of must retain embedded CR and LF as content and all lone units.
    const head = ['/*\ud800😀\udc00\rcontent\nnext', 'stored*/', '.a {', '  --early: #AbC;',
        '  width: calc(1px + 2px);', '  color: var(--e);', '}'];
    const count = 1200, repeat = 'a{z:0}';
    const tail = ['.b {', '  --late: blue;', '  color: var(--l);', '  content: "🦀";', '}'];
    const doc = Text.of([...head, ...Array(count).fill(repeat), ...tail]);
    assert.deepEqual(doc.toJSON(), [...head, ...Array(count).fill(repeat), ...tail]);
    const source = doc.toString(), viewport = {from: 0, to: 4200};
    const headChange = [source.indexOf('😀') + 1, source.indexOf('😀') + 2, units('x')];
    const tailChange = [source.lastIndexOf('blue'), source.lastIndexOf('blue') + 4, units('teal')];
    const completionAt = [source.indexOf('var(--e') + 7, source.indexOf('var(--l') + 7];
    const foldLines = [3, head.length + count + 1];
    const indentLines = [4, head.length + count + 2];
    const bracketsAt = [source.indexOf('{'), source.lastIndexOf('{')];
    const highlightRanges = [[0, head.join('\n').length], [bracketsAt[1], doc.length]];
    emit({head: head.map(units), count, repeat: units(repeat), tail: tail.map(units), viewport,
        headChange, tailChange, completionAt, foldLines, indentLines, bracketsAt, highlightRanges});

    const lineSeparator = EditorState.lineSeparator.of('|');
    function snapshot(step, state) {
        const tree = syntaxTree(state), len = state.doc.length;
        const context = state.field(Language.state).context;
        const probes = completionAt.map(pos => {
            const result = cssCompletionSource(new CompletionContext(state, pos, true));
            const options = result?.options.map(option => units(option.label));
            let parent = null;
            const selected = state.update({selection: {anchor: pos}}).state;
            selectParentSyntax({state: selected, dispatch(tr) {
                parent = [tr.state.selection.main.from, tr.state.selection.main.to];
            }});
            return {completion: result ? [result.from, options] : null, parent};
        });
        const folds = foldLines.map(n => {
            const line = state.doc.line(n);
            return span(foldable(state, line.from, line.to));
        });
        const indents = indentLines.map(n => getIndentation(state, state.doc.line(n).from) ?? null);
        const bracket = (at, direction, config) => {
            const result = matchBrackets(state, at, direction, config);
            return result ? [span(result.start), span(result.end), result.matched] : null;
        };
        const brackets = [...bracketsAt.map(at => bracket(at, 1)),
            bracket(len, -1), bracket(bracketsAt[1], 1, {maxScanDistance: 1})];
        const highlights = highlightRanges.map(([start, end]) => {
            const result = [];
            highlightTree(tree, {style(list) {
                return list.map(tag => {
                    assert(tagNames.has(tag), `unknown CSS tag ${tag}`);
                    return tagNames.get(tag);
                }).join(' ') || null;
            }}, (from, to, tags) => {
                const last = result.at(-1);
                if (last && last[1] === from && last[2] === tags) last[1] = to;
                else result.push([from, to, tags]);
            }, start, end);
            return result;
        });
        emit({step, cutoff: context.treeLen, length: tree.length, complete: !!syntaxTreeAvailable(state, len),
            nodes: fingerprint(rows(tree)), probes, folds, indents, brackets, highlights,
            sources: completionAt.map(pos => state.languageDataAt('autocomplete', pos).length)});
    }
    const insert = ([from, to, text]) => ({from, to, insert: String.fromCharCode(...text)});
    const delay = (callsBeforeTimeout) => {
        let calls = 0;
        Date.now = () => fixedTime() + (++calls > callsBeforeTimeout ? 21 : 0);
    };
    Date.now = fixedTime;
    const view = {
        state: EditorState.create({doc, extensions: [lineSeparator, support()]}),
        viewport, hasFocus: true,
        plugin(plugin) { return this.worker ??= plugin.create(this); },
        dispatch(spec) {
            const tr = this.state.update(spec);
            this.state = tr.state;
            this.worker?.update({view: this, docChanged: tr.docChanged, selectionSet: !!tr.selection});
        },
    };
    snapshot('initial', view.state);
    const retained = view.state, initialTree = syntaxTree(retained);
    delay(130);
    snapshot('timed out initial', EditorState.create({doc, extensions: support()}));
    Date.now = fixedTime;
    snapshot('unexpired edit', retained.update({changes: insert(headChange)}).state);
    delay(130);
    view.dispatch({changes: insert(headChange)});
    Date.now = fixedTime;
    snapshot('edited', view.state);
    assert.notEqual(syntaxTree(view.state), initialTree);
    assert.equal(retained.doc.toString(), source);

    // Instantiate the actual pinned view plugin via its exported query. The
    // host only supplies geometry, timers and dispatch; no parser or UI shim.
    const setTimeoutOriginal = globalThis.setTimeout;
    globalThis.setTimeout = fn => (fn(), 0);
    try {
        assert(syntaxParserRunning(view));
        const wake = () => {
            assert.equal(idle.size, 1);
            const [[id, callback]] = idle;
            idle.delete(id);
            callback({timeRemaining: () => 100});
        };
        wake();
        snapshot('idle viewport', view.state);
        assert(!syntaxTreeAvailable(view.state, doc.length));
        wake();
        snapshot('idle EOF', view.state);
        assert(syntaxTreeAvailable(view.state, doc.length));
        assert(!syntaxParserRunning(view));
        const full = view.state;
        assert.deepEqual(rows(syntaxTree(full)), rows(stock.parser.parse(full.doc.toString())));

        // A separate partial state has not shared the worker's mutable context.
        // Give it the same unrestricted target as the completed state.
        const cold = EditorState.create({doc: full.doc, extensions: [lineSeparator, support()]});
        cold.field(Language.state).context.updateViewport({from: 0, to: doc.length});
        delay(130);
        const coldTailEdit = cold.update({changes: insert(tailChange)}).state;
        Date.now = fixedTime;
        snapshot('cold tail edit', coldTailEdit);
        delay(130);
        view.dispatch({changes: insert(tailChange)});
        Date.now = fixedTime;
        snapshot('warm tail edit', view.state);
        const cutoff = 312;
        const stopped = stoppedTree(stock.parser, view.state.doc.toString(), cutoff);
        emit({step: 'published prefix fork', cutoff, length: stopped.length, complete: false, nodes: fingerprint(rows(stopped))});
        assert.equal(view.state.doc.toString(), coldTailEdit.doc.toString());
        assert(syntaxTree(view.state).length > syntaxTree(coldTailEdit).length);
        function* buffers(tree) {
            for (const child of tree.children ?? []) {
                yield child;
                yield* buffers(child);
            }
        }
        const reused = new Set(buffers(syntaxTree(full)));
        assert([...buffers(syntaxTree(view.state))].some(child => reused.has(child)));
        assert(syntaxParserRunning(view));
        wake();
        snapshot('warm idle EOF', view.state);
        assert(syntaxTreeAvailable(view.state, doc.length));
    } finally {
        view.worker?.destroy();
        globalThis.setTimeout = setTimeoutOriginal;
    }

    const styles = stock.configure({top: 'Styles', strict: true, props: [
        marker.add(type => type.name === 'Styles' ? 7 : type.name === 'ColorLiteral' ? 8 : undefined),
        languageDataProp.add(type => type.name === 'Styles' ? alternate : undefined),
    ]});
    const inline = ['/*\ud800😀\udc00\r*/', '--x: #abc;', 'width: calc(1px + 2px);'];
    const state = EditorState.create({doc: Text.of(inline), extensions: [lineSeparator, styles,
        support().support]});
    const strict = {from: state.doc.length, insert: '['};
    let offset;
    assert.throws(() => state.update({changes: strict}).state, error => {
        assert(error instanceof SyntaxError);
        const match = /^No parse at (\d+)$/.exec(error.message);
        assert(match, error.message);
        offset = Number(match[1]);
        return true;
    });
    const invalid = state.doc.replace(strict.from, strict.from, Text.of([strict.insert]));
    assert.throws(() => EditorState.create({doc: invalid, extensions: [lineSeparator, styles]}),
        {name: 'SyntaxError', message: `No parse at ${offset}`});
    emit({step: 'configured styles', lines: inline.map(units), nodes: rows(syntaxTree(state)),
        probe: state.languageDataAt('probe', 1), sources: state.languageDataAt('autocomplete', 1).length,
        strictError: offset});
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
