// Capture with crates/parity-tests/tests/fixtures/capture_browser_fixture.mjs and @codemirror/autocomplete.
import {
    autocompletion, closeCompletion, currentCompletions, moveCompletionSelection,
    selectedCompletionIndex, setSelectedCompletion, startCompletion,
} from '@codemirror/autocomplete';
import {EditorView} from '@codemirror/view';

function expect(actual, expected) {
    if (actual !== expected) throw Error(`Expected ${expected}, got ${actual}`);
}

const cases = [
    ['sticky', 11, 4, 'open up s7 s6 s5 clear bottom top s2 bottom s6 clear close open'],
    ['refresh', 11, 4, 'open s6 s5 type refresh down s6 bottom clear reply s10 refresh short refresh empty'],
    ['even', 10, 4, 'open s5 s6 s5 s1 s4 s6'],
    ['single', 3, 1, 'open bottom bottom top'],
    ['fits', 4, 4, 'open s3 clear'],
    ['default', 103, '-', 'open s102 s100 top s99 clear'],
];
const rows = [];
for (const [name, total, max, sequence] of cases) {
    const options = Array.from({length: total}, (_, i) => ({
        label: `x${String(i).padStart(3, '0')}`,
        section: {name: i < 3 ? 'A' : i < 7 ? 'B' : 'C'},
    }));
    const replies = [];
    const view = new EditorView({parent: document.body, extensions: [autocompletion({
        interactionDelay: 0, selectOnOpen: max === '-',
        ...(max === '-' ? {} : {maxRenderedOptions: max}),
        override: [context => new Promise(resolve => replies.push([resolve, context.pos]))],
    })]});
    const tooltip = () => view.dom.querySelector('.cm-tooltip-autocomplete');
    const list = () => tooltip()?.querySelector('ul');
    async function reply(action) {
        for (let i = 0; !replies.length && i < 100; i++)
            await new Promise(resolve => setTimeout(resolve, 5));
        expect(replies.length, 1);
        const [resolve, to] = replies.shift();
        resolve(action === 'empty' ? null : {from: 0, to, validFor: /^x?$/,
            options: action === 'short' ? options.slice(0, 3) : options});
        await Promise.resolve();
    }
    try {
        for (const action of sequence.split(' ')) {
            let handled = '-';
            if (action === 'open' || action === 'refresh') {
                expect(startCompletion(view), true);
                if (action === 'open') await reply(action);
            } else if (['reply', 'short', 'empty'].includes(action)) {
                await reply(action);
            } else if (action === 'close') {
                expect(closeCompletion(view), true);
            } else if (action === 'type') {
                view.dispatch({changes: {from: 0, insert: 'x'}, selection: {anchor: 1}, userEvent: 'input.type'});
            } else if (action === 'up' || action === 'down') {
                handled = Number(moveCompletionSelection(action === 'down')(view));
            } else if (action === 'top' || action === 'bottom') {
                const ul = list();
                const y = action === 'top' ? ul.firstChild.getBoundingClientRect().top - 1
                    : ul.lastChild.getBoundingClientRect().bottom + 1;
                ul.dispatchEvent(new MouseEvent('mousedown', {bubbles: true, cancelable: true, clientY: y}));
            } else {
                view.dispatch({effects: setSelectedCompletion(action === 'clear' ? -1 : Number(action.slice(1)))});
            }
            const ul = list();
            let plan = ['-', '-', '-', '-', '-', '-'];
            if (ul) {
                const rendered = Array.from(ul.querySelectorAll('li'), li => Number(li.id.split('-').at(-1)));
                const from = rendered[0], to = rendered.at(-1) + 1;
                const headers = [];
                Array.from(ul.querySelectorAll('li')).forEach((li, i) => {
                    expect(rendered[i], from + i);
                    expect(li.querySelector('.cm-completionLabel').textContent, options[from + i].label);
                    if (li.previousElementSibling?.matches('completion-section'))
                        headers.push(`${from + i}:${li.previousElementSibling.textContent}`);
                });
                const selected = ul.querySelector('li[aria-selected]');
                plan = [`${from}..${to}`,
                    ul.classList.contains('cm-completionListIncompleteTop') ? from - 1 : '-',
                    ul.classList.contains('cm-completionListIncompleteBottom') ? to : '-',
                    Number(tooltip().classList.contains('cm-tooltip-autocomplete-disabled')),
                    selected?.id.split('-').at(-1) ?? '-', headers.join(',') || '-',
                ];
            }
            rows.push([name, total, max, action, handled, currentCompletions(view.state).length,
                selectedCompletionIndex(view.state) ?? '-', ...plan].join('\t'));
        }
    } finally {
        view.destroy();
    }
}
globalThis.nativeSupport = rows;
