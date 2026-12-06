// node html_body_opener_routing.mjs <offline npm archives> > html_body_opener_routing.jsonl
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {setTimeout as wait} from 'node:timers/promises';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local SHA-512-pinned npm archives');
const scratch = mkdtempSync(join(tmpdir(), 'html-body-opener-routing.'));
const units = text => text.split('').map(ch => ch.charCodeAt(0));
const emit = row => console.log(JSON.stringify(row));
const span = ({from, to}) => [from, to];
const separator = '\r\n';
// Keep stored lines and lone surrogate units exact. Compress only long space runs.
const lines = doc => Array.from({length: doc.lines}, (_, i) => doc.line(i + 1).text
    .split(/( {32,})/).map((part, index) => index % 2 ? part.length : units(part)));

try {
    const {load, pins, installed} = pinnedModules(resolve(process.argv[2]), scratch, {offline: true});
    assert.equal(pins.get('@codemirror/lang-html').version, '6.4.12');
    assert.equal(pins.get('@lezer/html').version, '1.3.13');
    const {EditorState, Text} = await load('@codemirror/state');
    const {ensureSyntaxTree} = await load('@codemirror/language');
    const {html, htmlLanguage} = await load('@codemirror/lang-html');
    const {cssLanguage, cssCompletionSource} = await load('@codemirror/lang-css');
    const {javascriptLanguage, localCompletionSource} = await load('@codemirror/lang-javascript');
    const {php, phpLanguage} = await load('@codemirror/lang-php');
    const {parser} = await load('@lezer/html');
    const {IterMode, NodeProp} = await load('@lezer/common');
    const {ViewPlugin} = await load('@codemirror/view');
    const {acceptCompletion, autocompletion, CompletionContext, completionStatus,
        currentCompletions, pickedCompletion, setSelectedCompletion, startCompletion} =
        await load('@codemirror/autocomplete');
    emit({pins: [...installed.keys()].sort().map(name => {
        const {version, integrity} = pins.get(name);
        return [name, version, integrity];
    })});

    const support = html({autoCloseTags: false});
    const data = [[htmlLanguage, 'H'], [cssLanguage, 'C'], [javascriptLanguage, 'J'], [phpLanguage, 'P']]
        .map(([lang, probe]) => lang.data.of({probe}));
    const completion = autocompletion({interactionDelay: 0});
    const pluginSpec = completion.find(ext => ext instanceof ViewPlugin);
    assert(pluginSpec);

    function nodes(tree, origin = 0) {
        const rows = [];
        let depth = 0;
        tree.iterate({mode: IterMode.IgnoreMounts, enter(node) {
            rows.push([depth++, node.type.id, node.name, origin + node.from, origin + node.to, node.type.isError]);
        }, leave() { depth--; }});
        return rows;
    }

    function snapshot(state, sparse) {
        const tree = ensureSyntaxTree(state, state.doc.length, 5000);
        assert(tree);
        const htmlOverlay = sparse ? tree.prop(NodeProp.mounted) : null;
        const ranges = htmlOverlay?.overlay ?? [{from: 0, to: state.doc.length}];
        const origin = ranges[0].from;
        const htmlTree = htmlOverlay?.tree ?? tree;
        const source = state.doc.toString();
        const syntax = [true, false].map(strict => {
            try {
                return {nodes: nodes(parser.configure({strict}).parse(source, [], ranges), origin)};
            } catch (error) {
                const match = /^No parse at (\d+)$/.exec(error.message);
                if (!(error instanceof SyntaxError) || !match) throw error;
                return {offset: Number(match[1])};
            }
        });
        assert.deepEqual(nodes(htmlTree, origin), syntax[1].nodes);
        const mounts = [];
        const positions = new Set();
        htmlTree.iterate({mode: IterMode.IgnoreMounts, enter(node) {
            const child = node.tree?.prop(NodeProp.mounted);
            if (!child) return;
            const outer = child.overlay?.[0] ?? {from: 0, to: node.to - node.from};
            const from = origin + node.from + outer.from, to = origin + node.from + outer.to;
            const parts = ranges.map(range => [Math.max(from, range.from), Math.min(to, range.to)])
                .filter(([a, b]) => a < b);
            mounts.push([[from, to], parts, nodes(child.tree)]);
            if (node.name !== 'Attribute') {
                for (const pos of [from - 1, from, from + 1, to - 1, to, to + 1]) positions.add(pos);
            }
        }});
        for (let i = 1; i < ranges.length; i++) {
            const left = ranges[i - 1].to, right = ranges[i].from;
            for (const pos of [left, left + 1, right - 1, right, right + 1]) positions.add(pos);
        }
        const probes = [...positions].sort((a, b) => a - b).filter(pos => pos <= state.doc.length)
            .map(pos => [pos, [-1, 0, 1].map(side => state.languageDataAt('probe', pos, side)[0]).join('')]);
        return {lines: lines(state.doc), ranges: ranges.map(span), syntax, mounts, probes};
    }

    async function pick(state, label, source) {
        const pos = state.selection.main.head;
        assert(state.languageDataAt('autocomplete', pos, -1).includes(source));
        const result = source(new CompletionContext(state, pos, true));
        assert(result?.options.some(item => item.label === label), `missing candidate: ${label}`);
        let picked;
        const view = {state, dispatch(spec) {
            const startState = this.state, tr = startState.update(spec);
            this.state = tr.state;
            if (tr.annotation(pickedCompletion)) picked = tr;
            plugin.update({startState, state: tr.state, transactions: [tr], selectionSet: !!tr.selection,
                docChanged: tr.docChanged});
        }};
        const plugin = pluginSpec.create(view);
        assert(startCompletion(view));
        for (let i = 0; i < 100 && completionStatus(view.state) === 'pending'; i++) await wait(5);
        assert.equal(completionStatus(view.state), 'active');
        const index = currentCompletions(view.state).findIndex(item => item.label === label);
        assert(index >= 0, label);
        const item = currentCompletions(view.state)[index];
        view.dispatch({effects: setSelectedCompletion(index)});
        assert(acceptCompletion(view));
        assert.equal(picked.annotation(pickedCompletion), item);
        assert(picked.isUserEvent('input.complete') && picked.scrollIntoView);
        return {endpoints: [result.from, result.to ?? null], label: units(label),
            caret: view.state.selection.main.head, state: view.state};
    }

    const padTail = (body, close) => body + ' '.repeat(1024 - body.replace('¦', '').length - close.length) + close;
    for (const [name, markup, source, label, sparse = false] of [
        ['stylesheet with a standalone opener', '<main>😀<style title="\ud800\r\n😀" ' + ' '.repeat(1024) + '>' +
            padTail('p { color: re¦ }', '</style>') + '</main>', cssCompletionSource, 'red'],
        ['script with an opener materialized by a nested attribute', '<main>😀<script style="color:red">' +
            padTail('/*\ud800*/ const item = "😀"; ite¦;', '</script>') + '</main>', localCompletionSource, 'item'],
        ['script with an excluded gap in a string', '<?php /* prefix */ ?><main><script title="😀" ' + ' '.repeat(1024) + '>' +
            padTail('const item = "😀<?php /* keep this gap */ ?>\udc00"; ite¦;', '</script>') + '</main>',
            localCompletionSource, 'item', true],
        ['unclosed style body at EOF', '<main>😀<style title="😀" ' + ' '.repeat(1024) + '>p {}/*\udc00*/'],
        ['ordinary short opener with a packed body', '<main>😀<script>0</script></main>'],
    ]) {
        const caret = markup.indexOf('¦');
        const clean = markup.replace('¦', '');
        const state = EditorState.create({doc: Text.of(clean.split('\n')), selection: {anchor: Math.max(0, caret)},
            extensions: [sparse ? [php({baseLanguage: support.language}), support.support] : support,
                data, completion, EditorState.lineSeparator.of(separator)]});
        const before = snapshot(state, sparse);
        const row = {name, sparse, before};
        if (source) {
            const edit = await pick(state, label, source);
            row.pick = {source: source === cssCompletionSource ? 'css' : 'js', pos: caret,
                endpoints: edit.endpoints, label: edit.label, caret: edit.caret, after: snapshot(edit.state, sparse)};
            assert.deepEqual(snapshot(state, sparse), before);
        }
        emit(row);
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
