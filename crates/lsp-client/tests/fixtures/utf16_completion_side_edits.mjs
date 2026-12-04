// node crates/lsp-client/tests/fixtures/utf16_completion_side_edits.mjs <npm-archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const root = mkdtempSync(join(tmpdir(), 'lsp-completion-side-edits-'));
try {
    const {load, pins} = pinnedModules(resolve(process.argv[2]), root, {offline: true});
    const {LSPClient, LSPPlugin, serverCompletionSource} = await load('@codemirror/lsp-client');
    const {Annotation, EditorSelection, EditorState, StateEffect, Text, Transaction} = await load('@codemirror/state');
    const {CompletionContext, pickedCompletion} = await load('@codemirror/autocomplete');
    const pin = pins.get('@codemirror/lsp-client');
    const uri = 'file:///memory/completion-side-edits.txt';
    const units = text => Array.from({length: text.length}, (_, i) => text.charCodeAt(i));
    const range = (line, from, to) => ({start: {line, character: from}, end: {line, character: to}});
    const side = (line, from, to, newText) => ({range: range(line, from, to), newText});
    const result = (...items) => ({isIncomplete: false, itemDefaults: {editRange: range(1, 0, 3)}, items});
    const item = (edits, fields) => ({label: 'print', additionalTextEdits: edits,
        command: {command: 'unused', title: 'unused'}, ...fields});
    const snapshot = tr => {
        const changes = [];
        tr.changes.iterChanges((from, to, _fromB, _toB, insert) => {
            changes.push([from, to, insert.toJSON().map(units)]);
        }, true);
        return {lines: tr.newDoc.toJSON().map(units), changes,
            selection: tr.newSelection.ranges.map(r => [r.anchor, r.head]), main: tr.newSelection.mainIndex,
            picked: !!tr.annotation(pickedCompletion), event: tr.annotation(Transaction.userEvent),
            scroll: tr.scrollIntoView};
    };
    const extended = Annotation.define();
    const cases = [
        {name: 'retained range and raw ordered batch', lines: ['Ab😀\r\n\ud800c', 'pri\udfff', 'tail'],
            separator: '\n', reconfigure: '||', pick: 1,
            reply: result({label: 'unused'}, item([
                side(2, 4, 4, '\udc02'), side(0, 3, 3, '\ud801||\r\n'), side(0, 3, 3, '\ude02'),
                side(0, 6, 7, '\udfff'),
            ], {filterText: 'printer', textEdit: {range: range(1, 0, 4), newText: 'print||\ud803\nraw'}}))},
        {name: 'accepted mapping and endpoint touches', lines: ['abcdef', 'pri', 'tail', 'end'],
            before: [{from: 0, insert: 'X'}, {from: 2, insert: 'BLOCK'}, {from: 10, insert: 'n'}],
            after: [{from: 4, to: 5, insert: 'D'}, {from: 12, insert: 't'}, {from: 15, to: 16, insert: 'I'}],
            protectTyping: [1, 3], protectPick: [2, 3],
            reply: result(item([side(0, 0, 0, 'skip point'), side(0, 1, 2, 'B'), side(0, 2, 3, 'skip end'),
                side(0, 4, 5, 'skip start'), side(0, 5, 6, 'F'), side(2, 1, 3, 'skip interior'), side(3, 0, 1, 'E')]))},
        {name: 'overlap with primary and earlier side edits', reply: result(item([
            side(1, 1, 5, 'W'), side(1, 0, 2, 'N'), side(1, 1, 1, 'A'), side(1, 1, 1, 'B'),
        ]))},
        {name: 'out-of-line and out-of-column endpoints are skipped', reply: result(item([
            side(7, 0, 0, 'skip line'), side(0, 0, 100, 'skip column'), side(2, 0, 1, 'T'),
        ]))},
        {name: 'reversed side range fails the stock batch', reply: result(item([
            side(2, 0, 1, 'T'), side(0, 3, 1, 'reversed'),
        ]))},
        {name: 'reversed side range can be skipped by stock mapping', before: [{from: 0, to: 4, insert: 'HEAD'}],
            reply: result(item([side(0, 3, 1, 'reversed'), side(2, 0, 1, 'T')]))},
        {name: 'explicit empty list and empty chosen text', lines: ['h', 'priTAIL', 'priX'], selectTail: [4, 1],
            reply: result(item([], {label: '', filterText: 'printer'}))},
    ];
    console.log(JSON.stringify({package: `${pin.name}@${pin.version}`, integrity: pin.integrity, uri}));
    for (const c of cases) {
        const client = new LSPClient();
        client.workspace.requestFile = () => assert.fail('completion must not request a file');
        let receive, requestReady, last;
        const requested = new Promise(resolve => { requestReady = resolve; });
        await client.connect({subscribe(fn) { receive = fn; }, unsubscribe() {}, send(raw) {
            const {method, id} = JSON.parse(raw);
            const respond = value => queueMicrotask(() => receive(JSON.stringify({jsonrpc: '2.0', id, result: value})));
            switch (method) {
            case 'initialize': respond({capabilities: {completionProvider: {}, textDocumentSync: 2}}); break;
            case 'initialized': case 'textDocument/didOpen': case 'textDocument/didChange': case 'textDocument/didClose': break;
            case 'textDocument/completion': requestReady(() => respond(c.reply)); break;
            default: assert.fail(`unexpected method: ${method}`);
            }
        }}).initializing;

        const doc = Text.of(c.lines ?? ['header', 'priTAIL', 'tail']);
        const point = doc.line(2).from + 3;
        const selection = c.selectTail ? EditorSelection.create([
            EditorSelection.range(point + c.selectTail[0], point),
            EditorSelection.range(doc.line(3).to - c.selectTail[1], doc.line(3).to),
        ]) : EditorSelection.single(point);
        const hooks = [];
        const observe = (name, tr) => {
            if (!tr.isUserEvent('input.complete')) return false;
            hooks.push([name, snapshot(tr)]);
            return true;
        };
        const extensions = separator => [
            separator == null ? [] : EditorState.lineSeparator.of(separator),
            EditorState.allowMultipleSelections.of(!!c.selectTail),
            EditorState.changeFilter.of(tr => observe('change', tr) ? c.protectPick ?? true : c.protectTyping ?? true),
            EditorState.transactionFilter.of(tr => { observe('filter', tr); return tr; }),
            EditorState.transactionExtender.of(tr => observe('extend', tr) ? {annotations: extended.of(true)} : null),
        ];
        const view = {state: EditorState.create({doc, selection, extensions: extensions(c.separator)}),
            plugin: () => plugin, dispatch(...specs) {
                last = this.state.update(...specs);
                this.state = last.state;
                plugin.update(last);
            }};
        const plugin = new LSPPlugin(view, {client, uri, languageID: 'plaintext'});
        try {
            const pending = serverCompletionSource(new CompletionContext(view.state, point, true, view));
            const respondToCompletion = await requested;
            const apply = changes => {
                view.dispatch({changes, userEvent: 'input.type'});
                return last.changes;
            };
            const before = c.before && apply(c.before);
            if (before) client.sync();
            respondToCompletion();
            let completion = await pending;
            let {from, to} = completion;
            const requestRange = [from, to];
            const update = changes => {
                completion = completion.map(completion, changes);
                from = changes.mapPos(from, -1);
                to = changes.mapPos(to, 1);
            };
            if (before) update(before);
            const resolvedRange = [from, to];
            if (c.after) update(apply(c.after));
            if (c.reconfigure) view.dispatch({effects: StateEffect.reconfigure.of(extensions(c.reconfigure))});
            const option = completion.options[c.pick ?? 0];
            assert.equal(typeof option.apply, 'function');
            last = null;
            let error;
            try {
                option.apply(view, option, from, to);
            } catch (e) {
                assert(e instanceof RangeError && e.message.startsWith('Invalid change range'), c.name);
                error = e.message;
            }
            assert.equal(last == null, !!error);
            if (last) assert.equal(last.annotation(extended), true);
            const encoded = new Set(['label', 'filterText', 'newText']);
            console.log(JSON.stringify({...c, lines: doc.toJSON().map(units), point,
                selection: selection.ranges.map(r => [r.anchor, r.head]), requestRange, resolvedRange, mappedRange: [from, to],
                hooks, accepted: last ? snapshot(last) : null, error},
                (key, value) => encoded.has(key) && typeof value === 'string' ? units(value) : value));
        } finally {
            plugin.destroy();
            client.disconnect();
        }
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
