// Capture with capture_browser_fixture.mjs and @codemirror/lang-json,@codemirror/lint.
import {json, jsonParseLinter} from '@codemirror/lang-json';
import {diagnosticCount, forEachDiagnostic, forceLinting, linter} from '@codemirror/lint';
import {Compartment, EditorState, Text} from '@codemirror/state';
import {EditorView} from '@codemirror/view';

const units = s => Array.from({length: s.length}, (_, i) => s.charCodeAt(i));
const captures = [];
for (const {name, lines, syntax = false, separator = '', steps} of [
    {name: 'keep and repair a mapped point without installing syntax',
        lines: ['{', '  "😀\ud800": 1,', '  "error": }'], steps: [
            'idle', 'scan', [0, 0, [32, 32]], 'scan', [0, -1, units('{"😀\ud800":true}')], 'scan', 'remove', 'scan',
        ]},
    {name: 'a point at a pair interior', syntax: true,
        lines: ['?at position 16😀'], steps: ['idle', 'scan', [0, -1, units('null')], 'scan']},
    {name: 'stored lines with custom output separators', syntax: true, separator: '||',
        lines: ['["\ud800"\r', '"\udc00"]'], steps: ['scan', [0, -1, units('["\udc00",||"\ud800"]')], 'scan']},
    {name: 'stock syntax by itself does not lint', syntax: true,
        lines: ['{bad'], steps: ['remove', 'scan']},
    {name: 'a failed source leaves the prior point and open panel intact',
        lines: ['?at line 1 column 1'], steps: ['scan', [9, 10, [50]], 'scan']},
]) {
    const stock = jsonParseLinter();
    const slot = new Compartment();
    let scans = 0;
    const view = new EditorView({
        doc: Text.of(lines), parent: document.body, extensions: [syntax ? json() : [],
            separator ? EditorState.lineSeparator.of(separator) : [],
            slot.of(linter(view => { scans++; return stock(view); }, {autoPanel: true, delay: 10000})),
        ],
    });
    try {
        const results = [];
        for (const step of steps) {
            let failed = false;
            if (step === 'remove') view.dispatch({effects: slot.reconfigure([])});
            else if (Array.isArray(step)) {
                const [from, to, text] = step;
                view.dispatch({changes: {from, to: to === -1 ? view.state.doc.length : to, insert: String.fromCharCode(...text)}});
            } else if (step === 'scan') {
                try { forceLinting(view); } catch (error) {
                    if (!(error instanceof RangeError)) throw error;
                    failed = true;
                }
                await new Promise(resolve => setTimeout(resolve, 0));
            }
            const diagnostics = [];
            forEachDiagnostic(view.state, (d, from, to) => {
                diagnostics.push([from, to, d.from, d.to, d.severity, units(d.message)]);
            });
            const panel = view.dom.querySelector('.cm-panel-lint');
            const labels = Array.from(panel?.querySelectorAll('.cm-diagnosticText') ?? [], row => units(row.textContent));
            results.push({scans, failed, count: diagnosticCount(view.state), diagnostics, panel: !!panel, labels});
        }
        captures.push(JSON.stringify({name, lines: lines.map(units), syntax, separator: units(separator), steps, results}));
    } finally {
        view.destroy();
    }
}
globalThis.nativeSupport = captures;
