// Capture with crates/parity-tests/tests/fixtures/capture_browser_fixture.mjs
// and a complete SHA-512-pinned archive directory. Install @codemirror/autocomplete
// (including its dependencies). Use the real ready list and public accept command.
import {
    acceptCompletion, autocompletion, completionStatus, currentCompletions, hasNextSnippetField,
    nextSnippetField, pickedCompletion, selectedCompletion, setSelectedCompletion,
    snippetCompletion, startCompletion,
} from '@codemirror/autocomplete';
import {indentUnit} from '@codemirror/language';
import {EditorSelection, EditorState, Text, Transaction} from '@codemirror/state';
import {EditorView} from '@codemirror/view';

const check = (ok, message) => { if (!ok) throw new Error(message); };
const units = text => text === undefined ? '-' : text.split('').map(ch => ch.charCodeAt(0).toString(16)).join(',');
const selection = s => `${s.mainIndex}:${s.ranges.map(r => `${r.anchor},${r.head}`).join(';')}`;
const describe = tr => {
    const {label, apply, detail} = tr.annotation(pickedCompletion);
    return [units(label), typeof apply === 'function' ? '-' : units(apply), units(detail),
        tr.annotation(Transaction.time), Number(tr.isUserEvent('input.complete')),
        Number(tr.scrollIntoView), tr.effects.length, JSON.stringify(tr.changes.toJSON()),
        selection(tr.newSelection)].join('|');
};
const snapshot = state => [state.doc.toJSON().map(units).join(';'), selection(state.selection),
    Number(hasNextSnippetField(state))].join('|');
const rows = [];
for (const name of ['linked', 'plain', 'change-rejected', 'read-only', 'filtered-out']) {
    const snippet = snippetCompletion('${2:🦀}\r\n\t${1:名} / #{1:é}${0}',
        {label: '\ude00go', detail: '\ud801', type: 'keyword'});
    const plain = {label: '\ude00get', apply: 'text\udfff'};
    const wanted = name === 'plain' ? plain : snippet;
    const trace = [];
    const observe = (stage, tr) => {
        if (!tr.isUserEvent('input.complete')) return;
        check(tr.annotation(pickedCompletion) === wanted, 'incorrect picked object');
        trace.push(`${stage}:${describe(tr)}`);
    };
    let picking = false, accepted;
    const state = EditorState.create({
        doc: Text.of(['  😀gTAIL\ud800', 'x\udfff']),
        selection: EditorSelection.create([EditorSelection.range(9, 5), EditorSelection.cursor(12)]),
        extensions: [EditorState.allowMultipleSelections.of(true), EditorState.lineSeparator.of('||'),
            EditorState.readOnly.of(name === 'read-only'), indentUnit.of('\t'),
            EditorState.changeFilter.of(tr => {
                observe('change', tr);
                return !tr.isUserEvent('input.complete') || name !== 'change-rejected';
            }),
            EditorState.transactionFilter.of(tr => { observe('filter', tr); return tr; }),
            EditorState.transactionExtender.of(tr => { observe('extend', tr); return null; }),
            autocompletion({filterStrict: true, interactionDelay: 0, compareCompletions: () => 0,
                override: [() => ({from: name === 'filtered-out' ? 2 : 3, to: 5,
                    options: [plain, snippet]})]}),
        ],
    });
    const view = new EditorView({state, parent: document.body,
        dispatchTransactions(transactions, editor) {
            if (picking) {
                check(transactions.length === 1, 'expected one pick transaction');
                [accepted] = transactions;
            }
            editor.update(transactions);
        },
    });
    const clock = Date.now;
    Date.now = () => 4241;
    try {
        check(startCompletion(view), 'start declined');
        for (let i = 0; i < 200 && completionStatus(view.state) === 'pending'; i++)
            await new Promise(resolve => setTimeout(resolve, 5));
        check(completionStatus(view.state) === (name === 'filtered-out' ? null : 'active'),
            `${name}: unexpected status`);
        const ready = currentCompletions(view.state);
        if (name !== 'filtered-out') {
            check(ready.length === 2 && ready[0] === plain && ready[1] === snippet, 'unexpected list');
            view.dispatch({effects: setSelectedCompletion(ready.indexOf(wanted))});
            check(selectedCompletion(view.state) === wanted, 'wrong selected row');
        } else {
            check(ready.length === 0, 'nonmatching row was published');
        }
        const start = view.state;
        Date.now = () => 4242;
        picking = true;
        const handled = acceptCompletion(view);
        picking = false;
        check(handled === (name !== 'read-only' && name !== 'filtered-out'), `${name}: unexpected pick`);
        check(handled ? accepted?.startState === start && accepted.state === view.state
            : accepted === undefined && view.state === start, `${name}: unexpected dispatch`);
        const states = [snapshot(view.state)];
        if (name === 'linked') {
            for (let i = 0; i < 2; i++) {
                check(nextSnippetField(view), 'missing tab stop');
                states.push(snapshot(view.state));
            }
            check(!nextSnippetField(view), 'unexpected tab stop');
        }
        rows.push([name, ready.map(item => item === snippet ? 'S' : 'T').join('') || '-',
            trace.join('#') || '-', accepted ? describe(accepted) : 'blocked', ...states].join('\t'));
    } finally {
        Date.now = clock;
        view.destroy();
    }
}
globalThis.nativeSupport = rows;
