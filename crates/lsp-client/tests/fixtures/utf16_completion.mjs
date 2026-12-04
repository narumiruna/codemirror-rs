// Replay with crates/parity-tests/tests/fixtures/capture_browser_fixture.mjs
// using local npm archives. Node also runs from verified offline node_modules.
import {Annotation, EditorSelection, EditorState, StateEffect, Text, Transaction} from '@codemirror/state';
import {EditorView} from '@codemirror/view';
import {indentUnit} from '@codemirror/language';
import {CompletionContext, acceptCompletion, autocompletion, completionStatus, currentCompletions,
    hasNextSnippetField, hasPrevSnippetField, insertCompletionText, nextSnippetField, pickedCompletion,
    prevSnippetField, setSelectedCompletion, startCompletion} from '@codemirror/autocomplete';
import {LSPClient, LSPPlugin, serverCompletionSource} from '@codemirror/lsp-client';

const uri = 'file:///memory/completion.txt';
const units = text => Array.from({length: text.length}, (_, i) => text.charCodeAt(i));
const range = (from, to, startLine = 1, endLine = startLine) => ({
    start: {line: startLine, character: from}, end: {line: endLine, character: to},
});
const ir = (insert, replace) => ({insert, replace});
const list = (itemDefaults, ...items) => ({itemDefaults, items, isIncomplete: false});
const edits = (editRange, ...items) => list({editRange}, ...items);
const codeUnits = new Set(['label', 'filterText', 'insertText', 'textEditText', 'newText', 'triggerCharacter']);
const extended = Annotation.define();
const snapshot = (state, transaction) => ({
    lines: state.doc.toJSON().map(units),
    selection: state.selection.ranges.map(({anchor, head}) => [anchor, head]),
    main: state.selection.mainIndex,
    next: hasNextSnippetField(state), prev: hasPrevSnippetField(state),
    scroll: transaction?.scrollIntoView ?? null,
});
const metadata = option => ({filter: units(option.label), display: units(option.displayLabel),
    insert: typeof option.apply === 'function' ? null : units(option.apply ?? option.label)});
const encode = value => JSON.stringify(value, (key, text) => codeUnits.has(key) && typeof text === 'string' ? units(text) : text);
const check = (condition, message) => { if (!condition) throw new Error(message); };
const cases = [
    {name: 'raw position and default insert arm', lines: ['side\r\nline', 'x\r😀q', 'tail'], column: 3,
        separator: '||', triggered: true, pick: 1,
        reply: list({editRange: ir(range(3, 4, 9, 8), range(0, 5)), insertTextFormat: 1},
            {label: '\udfff', textEdit: {range: range(0, 1), newText: 'ignored'}},
            {label: 'D\ud800', filterText: 'F\udfff', textEdit: {range: range(1, 2), newText: '\ud801||\ude00\nraw'},
                textEditText: 'not this', insertText: 'nor this'})},
    {name: 'first item insert arm', separator: '\r\n', pick: 1,
        reply: [{label: 'other', textEdit: {...ir(range(1, 3), range(1, 4)), newText: 'other'}},
            {label: 'text', textEditText: '\ud800\nraw\r\n\udc00', insertText: 'unused'}]},
    {name: 'empty explicit strings fall back to insertText', separator: '\n',
        reply: edits(range(0, 3), {label: 'print', filterText: '', textEdit: {range: range(0, 3), newText: ''},
            textEditText: '', insertText: '\ud800\r\n\udc00'})},
    {name: 'label fallback and default separator', reply: [{label: 'print\ud800\r\udc00\r\nend', filterText: 'printer', insertText: ''}]},
    {name: 'empty apply string uses filter label', active: true,
        reply: [{label: '', filterText: 'print'}]},
    {name: 'requested word characters', lines: ['header', 'a-pri', 'tail'], word: '-', reply: [{label: 'print'}]},
    {name: 'no word', lines: ['header', ':', 'tail'], reply: [{label: 'print'}]},
    {name: 'empty items ignore default range', reply: edits(range(0, 3))},
    {name: 'null reply', reply: null},
    {name: 'incomplete plain format override', reply: {...list({insertTextFormat: 2},
        {label: 'print', insertTextFormat: 1}, {label: 'snippet'}), isIncomplete: true}},
    {name: 'column spill within document', reply: edits(range(2, 5), {label: 'print'})},
    {name: 'out of bounds range', noPick: true, reply: edits(range(0, 100), {label: 'print'})},
    {name: 'reversed range', noPick: true, reply: edits(range(3, 1), {label: 'print'})},
    {name: 'accepted mapping before response and before pick', active: true, separator: '\n', reconfigure: '||',
        reply: edits(range(0, 3), {label: 'xprinter', textEditText: 'xprint||\ud800\nraw'}),
        // First shift the entire range and insert at its start. Then type at its end.
        before: [{from: 0, insert: 'P\n'}, {from: 7, insert: 'x'}], after: [{from: 13, insert: 'n'}]},
    {name: 'linked snippet pick after indent reconfiguration', lines: ['head', ' \tpriTAIL\udfff', 'end'],
        column: 5, selectTail: 4, separator: '||', indent: '\t', pick: 1,
        navigate: ['prev', 'next', 'prev', 'next', 'next', 'next'],
        reply: edits(range(2, 5), {label: 'print'}, {label: 'selected\udc00', filterText: 'printer\ud800',
            insertTextFormat: 2, textEdit: {range: range(1, 2), newText: '\ud800${2:😀}\r\n\t${1:\udfff} / #{1:名}||$0'},
            textEditText: 'unused', insertText: 'also unused',
            additionalTextEdits: [{range: range(0, 4, 0), newText: 'SIDE EDIT'}], command: {command: 'unused', title: 'unused'}})},
    {name: 'snippet escape precedence and default indent', navigate: ['next', 'next'],
        reply: list({insertTextFormat: 2}, {label: 'print',
            textEditText: String.raw`\$1|\\$02|\\\$3|\}|\{|\]|\\}|$` + '\u0661\ud800\r\tend$0'})},
    {name: 'snippet maps the accepted filtered draft', navigate: ['next'], protectTyping: true,
        before: [{from: 1, insert: 'BLOCK'}, {from: 5, insert: '!\n'}, {from: 7, insert: 'x'}],
        after: [{from: 13, insert: 'n'}],
        reply: list({editRange: range(0, 3), insertTextFormat: 2},
            {label: 'xprinter', insertText: '${1:\ud803}$0'})},
    {name: 'snippet pick filtered out by change hook', navigate: ['next'], rejectPick: true,
        reply: [{label: 'print', insertTextFormat: 2, insertText: '${1:one}\n\t${2:two}$0'}]},
    {name: 'empty snippet action does not fall back to filter label', navigate: [],
        reply: [{label: '', filterText: 'print', insertTextFormat: 2}]},
];

async function probe(c, browser) {
    const doc = Text.of(c.lines ?? ['header', 'pri', 'tail']);
    const point = c.column == null ? doc.line(2).to : doc.line(2).from + c.column;
    const contextExt = c.word ? EditorState.languageData.of(() => [{wordChars: c.word}]) : [];
    let receive, request, reply, plugin, view, last, picked;
    const client = new LSPClient();
    const capabilities = {textDocumentSync: 2, completionProvider: {triggerCharacters: ['\ud83d']}};
    const respond = (id, result) => queueMicrotask(() => receive(JSON.stringify({jsonrpc: '2.0', id, result})));
    await client.connect({subscribe(fn) { receive = fn; }, unsubscribe() {}, send(raw) {
        const message = JSON.parse(raw);
        if (message.method === 'initialize') respond(message.id, {capabilities});
        check(message.method !== 'workspace/executeCommand', 'the picker must not run an LSP command');
        if (message.method === 'textDocument/completion') {
            check(!request, 'unexpected repeat completion');
            request = message;
            reply = () => respond(message.id, c.reply);
            if (!c.before) reply();
        }
    }}).initializing;

    const isSnippet = c.navigate != null;
    const usePicker = browser && (c.active || isSnippet);
    const hooks = [];
    const observe = (name, tr) => {
        if (tr.isUserEvent('input.complete')) {
            check(typeof tr.annotation(pickedCompletion)?.apply === 'function', 'hook sees the snippet pick');
            hooks.push([name, tr.newDoc.toJSON().map(units)]);
            return true;
        }
        return false;
    };
    const hookExt = isSnippet ? [
        EditorState.changeFilter.of(tr => {
            if (observe('change', tr)) return !c.rejectPick;
            return c.protectTyping && tr.isUserEvent('input.type') ? [0, 2] : true;
        }),
        EditorState.transactionFilter.of(tr => { observe('filter', tr); return tr; }),
        EditorState.transactionExtender.of(tr => observe('extend', tr) ? {annotations: extended.of(true)} : null),
    ] : [];
    let resolved;
    const browserExt = browser ? [client.plugin(uri, 'plaintext'), EditorView.updateListener.of(update => {
        last = update.transactions.at(-1);
        if (last?.isUserEvent('input.complete')) picked = last;
    })] : [];
    const pickerExt = usePicker ? autocompletion({interactionDelay: 0, activateOnTyping: false, override: [async context => {
        const result = await serverCompletionSource(context);
        resolved = result;
        return result;
    }]}) : [];
    const extensions = (separator, indent) => [contextExt, browserExt, pickerExt, hookExt,
        c.selectTail == null ? [] : EditorState.allowMultipleSelections.of(true),
        separator == null ? [] : EditorState.lineSeparator.of(separator), indent == null ? [] : indentUnit.of(indent)];
    const selection = c.selectTail == null ? {anchor: point} : EditorSelection.create([
        EditorSelection.range(point + c.selectTail, point), EditorSelection.cursor(doc.length),
    ]);
    const state = EditorState.create({doc, selection, extensions: extensions(c.separator)});
    if (browser) {
        view = new EditorView({state, parent: document.body});
    } else {
        view = {state, plugin: () => plugin, dispatch(...specs) {
            last = specs.length === 1 && specs[0] instanceof Transaction ? specs[0] : view.state.update(...specs);
            if (last.isUserEvent('input.complete')) picked = last;
            view.state = last.state;
            plugin.update(last);
        }};
        plugin = new LSPPlugin(view, {client, uri, languageID: 'plaintext'});
    }
    const wait = async condition => {
        for (let i = 0; i < 200; i++) {
            if (condition()) return;
            await new Promise(resolve => setTimeout(resolve, 10));
        }
        throw new Error(`timed out: ${c.name}`);
    };
    const later = [];
    const type = changes => {
        view.dispatch({changes, selection: {anchor: view.state.selection.main.head + changes.reduce((sum, e) => sum + e.insert.length, 0)}, userEvent: 'input.type'});
        later.push(last.changes);
    };
    try {
        let promise;
        if (usePicker) check(startCompletion(view), 'startCompletion');
        else promise = serverCompletionSource(new CompletionContext(view.state, point, !c.triggered, view));
        if (c.before) {
            await wait(() => request);
            type(c.before);
            client.sync();
            reply();
        }
        if (usePicker) await wait(() => completionStatus(view.state) === 'active');
        else resolved = await promise;
        check(request?.method === 'textDocument/completion', 'completion request');
        const row = {name: c.name, lines: doc.toJSON().map(units), point, separator: c.separator, word: c.word,
            method: request.method, params: request.params, paramsJSON: JSON.stringify(request.params),
            reply: c.reply, replyJSON: JSON.stringify(c.reply),
            before: c.before, after: c.after, reconfigure: c.reconfigure, pick: c.pick ?? 0,
            selectTail: c.selectTail, indent: c.indent, protectTyping: c.protectTyping, rejectPick: c.rejectPick};
        if (!resolved) return row;
        let {from, to} = resolved;
        row.requestRange = [from, to];
        row.options = resolved.options.map(metadata);
        const mapRange = changes => {
            from = changes.mapPos(from, -1);
            to = changes.mapPos(to, 1);
        };
        for (const changes of later) mapRange(changes);
        row.resolvedRange = [from, to];
        if (c.after) {
            type(c.after);
            mapRange(later.at(-1));
        }
        row.mappedRange = [from, to];
        const option = resolved.options[row.pick];
        if (c.reconfigure || c.indent) {
            view.dispatch({effects: StateEffect.reconfigure.of(extensions(c.reconfigure ?? c.separator, c.indent))});
        }
        if (isSnippet) {
            const toSelection = view.state.selection.main;
            row.replacement = [from, to === toSelection.from ? toSelection.to : to];
            check(typeof option.apply === 'function', 'expected snippet option');
            if (usePicker) {
                const index = currentCompletions(view.state).indexOf(option);
                check(index >= 0, 'the snippet must survive filtering');
                view.dispatch({effects: setSelectedCompletion(index)});
                check(acceptCompletion(view), `${c.name}: acceptCompletion`);
            } else {
                option.apply(view, option, from, to);
            }
            check(picked?.annotation(pickedCompletion) === option, 'pick annotates the actual selected option');
            const replaced = [];
            picked.changes.iterChangedRanges((from, to) => replaced.push([from, to]));
            check(JSON.stringify(replaced) === JSON.stringify(c.rejectPick ? [] : [row.replacement]), 'snippet replacement');
            row.snippet = {picked: metadata(option), hooks, extended: picked.annotation(extended),
                accepted: snapshot(view.state, picked), moves: []};
            for (const action of c.navigate) {
                const command = action === 'next' ? nextSnippetField : prevSnippetField;
                last = null;
                const moved = command(view);
                check(moved === !!last, 'navigation dispatch');
                row.snippet.moves.push({action, ...snapshot(view.state, last)});
            }
        } else if (option && !c.noPick) {
            const apply = option.apply || option.label;
            check(typeof apply === 'string', 'not a plain string pick');
            if (usePicker) {
                check(acceptCompletion(view), `${c.name}: acceptCompletion`);
                check(picked, 'expected input.complete');
                // Independently compare the real pick's changed interval to the replayed one.
                const pickedRanges = [];
                picked.changes.iterChangedRanges((from, to) => pickedRanges.push([from, to]));
                check(JSON.stringify(pickedRanges) === JSON.stringify([[from, to]]), 'mapped pick');
            } else {
                view.dispatch(insertCompletionText(view.state, apply, from, to));
            }
            row.accepted = view.state.doc.toJSON().map(units);
            row.selection = view.state.selection.main.head;
        }
        return row;
    } finally {
        if (browser) view.destroy();
        else plugin.destroy();
        client.disconnect();
    }
}

const browser = typeof document !== 'undefined';
const rows = [encode({package: '@codemirror/lsp-client@6.3.1',
    integrity: 'sha512-8uCLbozDGJKxEHKkPy3np4dNOvN1sLkRogsFkqm9QSK5nWwPktiqIeh+c9PWD1P3PUwnCgwfS1YWWNuuyts/dw==', uri})];
for (const c of cases) rows.push(encode(await probe(c, browser)));
if (browser) globalThis.nativeSupport = rows;
else console.log(rows.join('\n'));
