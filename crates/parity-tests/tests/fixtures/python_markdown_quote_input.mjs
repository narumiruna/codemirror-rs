// node crates/parity-tests/tests/fixtures/python_markdown_quote_input.mjs <archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'expected a directory of pinned npm archives');
const scratch = mkdtempSync(join(tmpdir(), 'cm-python-markdown-quotes.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {EditorState, EditorSelection, Text, Transaction} = await load('@codemirror/state');
    const {forceParsing} = await load('@codemirror/language');
    const {closeBrackets, insertBracket} = await load('@codemirror/autocomplete');
    const {markdown} = await load('@codemirror/lang-markdown');
    const {pythonLanguage} = await load('@codemirror/lang-python');
    const {jsonLanguage} = await load('@codemirror/lang-json');
    const host = markdown({codeLanguages: name => ({python: pythonLanguage, py: pythonLanguage,
        json: jsonLanguage})[name] ?? null});
    const fence = (...lines) => ['```python', ...lines, '```'].join('\n');
    const quote = (...lines) => fence(...lines).replace(/^/gm, '> ');
    const cases = [
        {name: 'plain existing opener', marked: fence('x = ¦"字"')},
        {name: 'quoted list opener', marked: '> - ```py\r\n>   x = ¦"😀"\r\n>   ```'},
        {name: 'quoted string interior', marked: quote('x = "🧪 ! ¦?"')},
        {name: 'untracked closer', marked: quote('x = "字¦"')},
        {name: 'after adjacent strings', marked: quote('x = "字" "🧪"¦;')},
        {name: 'after a completed string', marked: quote('x = "字"¦;')},
        {name: 'plain empty pair and tracked skip', marked: fence('x = ¦'), keys: '""'},
        {name: 'quoted prefixed triple and tracked skip', marked: '猫 😀\r\n\r\n' +
            quote('x = FR¦').replaceAll('\n', '\r\n'), keys: '""""'},
        {name: 'quoted single triple and tracked skip', marked: quote('x = rb¦'), keys: "''''"},
        {name: 'mixed-case prefix decoy', marked: quote('x = Fr¦')},
        {name: 'quoted multiline f-string text', marked: quote('x = f"""{1}', '💡 ! ¦?"""')},
        {name: 'quoted f-string expression', marked: quote('x = f"""{call(¦)}"""')},
        {name: 'quoted f-string inner opener', marked: quote(`x = f'''{call(¦"abc")}'''`)},
        {name: 'opener at start of a continuation segment', marked: quote('x = [', '¦"猫"]')},
        {name: 'before the excluded prefix', marked: quote('x = r"""abc!¦', '?"""')},
        {name: 'in the excluded prefix', marked: '> ```python\n> x = r"""abc\n>¦ ?"""\n> ```'},
        {name: 'after the excluded prefix', marked: quote('x = r"""abc', '¦?"""')},
        {name: 'nested quote first column', marked: '> > ```python\n> > x = """abc\n> > ¦?"""\n> > ```'},
        {name: 'last body endpoint', marked: quote('x = """abc!¦')},
        {name: 'unclosed fence at EOF', marked: '> ```python\n> x = """abc!¦'},
        {name: 'comment decoy', marked: quote('# r"decoy ! ¦?"')},
        {name: 'identifier suffix decoy', marked: quote('x = not_rf¦')},
        {name: 'prose decoy', marked: quote('x = "abc"') + '\n\nplain r"! ¦?"'},
        {name: 'unknown fence decoy', marked: quote('x = "abc"') + '\n\n```text\nx = ¦"abc"\n```'},
        {name: 'after closing marker', marked: quote('x = "abc"') + '¦'},
        {name: 'two Python mounts', marked: quote('x = ¦"🧪"') + '\n\n' + fence('x = ¦"猫"')},
        {name: 'Python and JSON mounts', marked: quote('x = ¦"🧪"') + '\n\n```json\n[¦"猫"]\n```'},
        {name: 'Python and prose carets', marked: quote('x = ¦"🧪"') + '\n\nplain ¦"猫"'},
        {name: 'main caret outside Python', marked: 'ready ¦!\n\n' + quote('x = r¦')},
        {name: 'string interior cancels multi-caret pairing', marked: quote('x = ¦"🧪"', 'y = "! ¦?"')},
        {name: 'explicit LF content CR at join', marked: '> ```python\r\n> x = r"""abc\r¦\n> ?"""\r\n> ```',
            separator: '\n'},
        {name: 'stored CR and LF in multiline string', marked: ['> ```python', '> x = r"""🧪\r!\n?',
            '> ok\r¦', '> ?"""', '> ```'], separator: '||'},
        {name: 'stored LF in single-line string', marked: ['> ```python', '> x = "🧪\r!\n¦?"', '> ```'],
            separator: '||'},
        {name: 'stored line prefixed triple and skip', marked: ['> ```python', '> x = """🧪\n\r!"""', '> y = r¦',
            '> ```'], separator: '||', keys: '""""'},
    ];
    for (const {name, marked, separator = null, keys = '"'} of cases) {
        const stored = Array.isArray(marked);
        const heads = [];
        let source = '';
        for (const ch of stored ? marked.join('\n') : marked) {
            if (ch === '¦') heads.push(separator ? source.length : source.replace(/\r\n?/g, '\n').length);
            else source += ch;
        }
        const logicalLines = stored ? marked.map(line => line.replaceAll('¦', '')) : null;
        const offsets = raw => separator ? at => Buffer.byteLength(raw.slice(0, at))
            : projectedOffsets(raw).byteAt;
        const initialHeads = heads.map(offsets(source));
        const view = {
            state: EditorState.create({doc: stored ? Text.of(logicalLines) : source,
                selection: EditorSelection.create(heads.map(pos => EditorSelection.cursor(pos))),
                extensions: [host, closeBrackets(), EditorState.allowMultipleSelections.of(true),
                    separator ? EditorState.lineSeparator.of(separator) : []]}),
            dispatch(spec) { this.state = this.state.update(spec).state; },
        };
        let raw = source;
        const steps = [...keys].map(key => {
            assert(forceParsing(view, view.state.doc.length, 5000), name);
            const state = view.state;
            const handled = insertBracket(state, key);
            const tx = handled ?? state.update(state.replaceSelection(key), {userEvent: 'input.type'});
            const byteAt = offsets(raw);
            const changes = [];
            tx.changes.iterChanges((from, to, _fromB, _toB, insert) => {
                changes.push([byteAt(from), byteAt(to), insert.toString()]);
            });
            let bytes = Buffer.from(raw);
            for (const [from, to, insert] of changes.slice().reverse()) {
                bytes = Buffer.concat([bytes.subarray(0, from), Buffer.from(insert), bytes.subarray(to)]);
            }
            raw = bytes.toString();
            assert.equal(separator ? raw : raw.replace(/\r\n?/g, '\n'), tx.newDoc.toString());
            view.state = tx.state;
            return {key, handled: handled != null, changes, event: tx.annotation(Transaction.userEvent),
                text: raw, heads: tx.newSelection.ranges.map(range => offsets(raw)(range.head))};
        });
        console.log(JSON.stringify({name, input: logicalLines ?? source, separator, heads: initialHeads, steps}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
