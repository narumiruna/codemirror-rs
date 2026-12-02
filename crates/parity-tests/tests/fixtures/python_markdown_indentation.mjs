// node crates/parity-tests/tests/fixtures/python_markdown_indentation.mjs <archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'expected a directory of pinned npm archives');
const scratch = mkdtempSync(join(tmpdir(), 'cm-python-markdown-indent.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {insertNewlineAndIndent, history, undo, undoDepth} = await load('@codemirror/commands');
    const {getIndentation, IndentContext, indentUnit, forceParsing} = await load('@codemirror/language');
    const {insertNewlineContinueMarkup, markdown} = await load('@codemirror/lang-markdown');
    const {pythonLanguage} = await load('@codemirror/lang-python');
    const {EditorState, Text} = await load('@codemirror/state');
    const quote = lines => lines.map(line => '> ' + line);
    const body = ['def café():', '\titems = ["🧪",', '\t\t"鳥",', '\t]',
        '\ttext = """multiline', '\t  content"""', '\treturn items', 'next = café()'];
    const header = ['# 前書き 😀 mentions Python', ''];
    const fenced = (lines, label = 'python') => ['```' + label, ...lines, '```'];
    const quoted = quote(fenced(body));
    const stored = quote(fenced(body.toSpliced(4, 2, '\ttext = """content LF\ninside',
        '\t  content CR\rinside"""\r')));
    const suite = '```python\nif café:\n```';
    const aligned = [...header, ...quote(fenced(['éléments = ["🧪",', '            "鳥"]']))].join('\n');
    const cases = [
        ['named contiguous', [...header, ...fenced(body), 'outside'].join('\n')],
        ['quoted at document start', quoted.join('\n')],
        ['quoted after Unicode prose', [...header, ...quoted, '', 'outside'].join('\n')],
        ['quoted raw CRLF', [...header, ...quoted].join('\r\n')],
        ['quoted raw lone CR', [...header, ...quoted].join('\r')],
        ['quoted indexed LF with content CR', [...header, ...quoted].map(line => line + '\r'), '\n'],
        ['quoted indexed custom separator', [...header, ...stored], '||'],
        ['fallback in a list', ['- Python', '', ...fenced(body, '').map(line => '  ' + line)].join('\n'), null, true],
        ['dedenting clauses', fenced(['if café:', '    pass', 'else:', '    pass', 'match choix:',
            '    case "鳥":', '        pass', '    case _:', '        pass']).join('\n')],
        ['Enter at an unfinished suite endpoint', suite, null, false, 'if café:'],
        ['Enter inside a quoted continuation', aligned, null, false, '"🧪",'],
        ['Enter between adjacent delimiters', fenced(['if café:', '   items = []']).join('\n'),
            null, false, 'items = ['],
    ];

    for (const [name, input, separator = null, fallback = false, enterAfter] of cases) {
        const raw = Array.isArray(input) ? input.join('\n') : input;
        const offsets = value => separator ? at => Buffer.byteLength(value.slice(0, at))
            : projectedOffsets(value).byteAt;
        const byte = offsets(raw);
        const host = fallback ? markdown({defaultCodeLanguage: pythonLanguage})
            : markdown({codeLanguages: name => name === 'python' ? pythonLanguage : null});
        const state = EditorState.create({doc: Array.isArray(input) ? Text.of(input) : raw,
            extensions: [host, history(), indentUnit.of('   '), EditorState.tabSize.of(4),
                separator ? EditorState.lineSeparator.of(separator) : []]});
        const view = {state, dispatch(tr) { this.state = tr.state; }};
        view.dispatch = view.dispatch.bind(view);
        assert(forceParsing(view, state.doc.length, 5000));
        const doc = view.state.doc.toString();
        const firstCode = doc.indexOf('items') >= 0 ? doc.indexOf('items') : doc.indexOf('[');
        const reference = firstCode >= 0 ? view.state.doc.lineAt(firstCode).from : null;
        const sites = new Set();
        for (let n = 1; n <= view.state.doc.lines; n++) {
            const {text, from, to} = view.state.doc.line(n);
            sites.add(from);
            sites.add(to);
            if (text.startsWith('> ')) {
                sites.add(from + 1);
                sites.add(from + 2);
            }
            for (const match of text.matchAll(/\[|\]|"""|\breturn\b|\b(?:else|case)\b|🧪/gu)) {
                sites.add(from + match.index);
                sites.add(from + match.index + match[0].length);
            }
        }
        const queries = [...sites].sort((a, b) => a - b).map(at => {
            const options = [{}, {simulateBreak: at}, {simulateBreak: at, simulateDoubleBreak: true},
                {overrideIndentation: start => start === reference ? 8 : -1}];
            return [byte(at), ...options.map(option => getIndentation(new IndentContext(view.state, option), at))];
        });
        let enter;
        if (enterAfter) {
            const at = doc.indexOf(enterAfter) + enterAfter.length;
            view.dispatch(view.state.update({selection: {anchor: at}}));
            assert(!insertNewlineContinueMarkup(view), 'Enter should defer to syntax indentation');
            assert(insertNewlineAndIndent(view));
            const result = view.state.doc.toString();
            enter = {at: byte(at), result, head: offsets(result)(view.state.selection.main.head),
                depth: undoDepth(view.state)};
            assert.equal(enter.depth, 1);
            assert(undo(view));
            assert.equal(view.state.doc.toString(), doc);
            assert.equal(view.state.selection.main.head, at);
        }
        console.log(JSON.stringify({name, input, separator, fallback,
            reference: reference === null ? null : byte(reference), queries, enter}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
