// Run with capture_browser_fixture.mjs, package @codemirror/lint and the verified archives.
import {lintGutter, linter, setDiagnostics} from '@codemirror/lint';
import {Compartment, EditorState} from '@codemirror/state';
import {EditorView, showTooltip} from '@codemirror/view';

const source = '🦀a\nbad\nzz';
const scenarios = [
    {name: 'default policy', steps: [
        ['open'], ['select', 2], ['publish'], ['edit', 0, 0, 'é'],
        ['edit', 9, 10, 'Z'], ['edit', 5, 5, 'x'], ['open'],
        ['publish-and-edit', 0, 0, 'x'], ['open'], ['exit'],
    ]},
    {name: 'keep override', policy: 'keep', steps: [
        ['open'], ['publish'], ['edit', 4, 4, '🐝'],
        ['publish-and-edit', 0, 0, 'é'], ['edit', 4, 8, ''], ['exit'],
    ]},
    {name: 'new hide policy', policy: 'keep', steps: [
        ['open'], ['configure', 'hide'], ['publish'], ['edit', 0, 0, 'é'],
    ]},
];

const rows = [];
for (const {name, policy = 'default', steps} of scenarios) {
    const calls = [];
    const policySlot = new Compartment();
    const config = kind => kind === 'default' ? [] : linter(null, {hideOn(tr, from, to) {
        calls.push([kind, from, to, tr.startState.doc.toString()]);
        return kind === 'hide';
    }});
    const editor = new EditorView({parent: document.body, state: EditorState.create({doc: source,
        extensions: [lintGutter({tooltipFilter: list => list.filter(d => d.message !== 'hidden')}),
            policySlot.of(config(policy))],
    })});
    const publication = (line, message) => setDiagnostics(editor.state, [
        {from: line.from, to: line.from + 3, severity: 'warning', message},
        {from: line.from, to: line.from + 1, severity: 'error', message: 'hidden'},
    ]);
    editor.dispatch(publication(editor.state.doc.line(2), 'original'));
    const outputs = [];
    for (const step of steps) {
        const [kind, from, to, insert] = step;
        calls.length = 0;
        if (kind === 'open') {
            editor.measure();
            const marker = editor.dom.querySelector('.cm-lint-marker');
            const timeout = window.setTimeout;
            let dwell;
            try {
                window.setTimeout = (callback, delay) => {
                    if (delay !== 300 || dwell) throw Error('unexpected gutter dwell');
                    dwell = callback;
                    return 0;
                };
                marker.onmouseover();
            } finally {
                window.setTimeout = timeout;
            }
            dwell();
        } else if (kind === 'select') {
            editor.dispatch({selection: {anchor: from}});
        } else if (kind === 'publish') {
            editor.dispatch(publication(editor.state.doc.line(2), 'replacement'));
        } else if (kind === 'edit') {
            editor.dispatch({changes: {from, to, insert}});
        } else if (kind === 'publish-and-edit') {
            const pos = editor.state.doc.line(2).from + insert.length;
            editor.dispatch({...publication({from: pos}, 'combined'), changes: {from, to, insert}});
        } else if (kind === 'configure') {
            editor.dispatch({effects: policySlot.reconfigure(config(from))});
        } else if (kind === 'exit') {
            window.dispatchEvent(new MouseEvent('mousemove', {clientX: -100, clientY: -100}));
        }
        editor.measure();
        const tip = editor.state.facet(showTooltip).find(Boolean);
        const messages = [...editor.dom.querySelectorAll('.cm-tooltip-lint .cm-diagnosticText')]
            .map(node => node.textContent);
        if (kind === 'open' && !tip) throw Error('gutter tooltip did not open');
        outputs.push({step, text: editor.state.doc.toString(), tip: tip ? {pos: tip.pos, messages} : null,
            calls: calls.slice()});
    }
    editor.destroy();
    rows.push({name, source, policy, outputs});
}
globalThis.nativeSupport = rows.map(row => JSON.stringify(row));
