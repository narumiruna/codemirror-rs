// Optional upstream capture (not a native parity test). From the repository root:
// node crates/parity-tests/tests/fixtures/stylesheet_byte_edits.mjs "$PINNED_ARCHIVES" > /tmp/stylesheet_byte_edits.jsonl
// sha256sum /tmp/stylesheet_byte_edits.jsonl
// Expected: 52 LF-terminated rows; 3abe6b992f1c2ec0537a5a542a52e098b6171439603523c566fe9fed6f214602.
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

const scratch = mkdtempSync(join(tmpdir(), 'stylesheet-byte-edits-'));
try {
    const {load} = pinnedModules(process.argv[2], scratch, {offline: true});
    const {css} = await load('@codemirror/lang-css');
    const {less} = await load('@codemirror/lang-less');
    const {sass} = await load('@codemirror/lang-sass');
    const {EditorState, Text} = await load('@codemirror/state');
    const {syntaxTree, getIndentation, foldable} = await load('@codemirror/language');
    const {CompletionContext} = await load('@codemirror/autocomplete');
    const {highlightTree, tagHighlighter, tags} = await load('@lezer/highlight');
    globalThis.document = {body: {style: {color: '', fontSize: ''}}};
    const highlighter = tagHighlighter([
        ...Object.entries(tags).filter(([, t]) => t.id != null).map(([name, tag]) => ({tag, class: name})),
        {tag: tags.special(tags.variableName), class: 'variableName.special'},
        {tag: tags.constant(tags.className), class: 'className.constant'},
    ]);
    function digest(value) {
        let hash = 2166136261;
        for (const ch of Buffer.from(JSON.stringify(value))) hash = Math.imul(hash ^ ch, 16777619);
        return hash >>> 0;
    }
    const optionSets = new WeakMap();
    function capture(state, stored) {
        const logical = state.doc.toString();
        const bytes = pos => Buffer.byteLength(logical.slice(0, pos).replaceAll('\n', stored ? '\n' : '\r\n'));
        const nodes = [], paint = [], lines = [], queries = [];
        const tree = syntaxTree(state);
        assert.equal(tree.length, logical.length);
        let depth = 0;
        tree.iterate({enter(n) { nodes.push([depth++, n.name, bytes(n.from), bytes(n.to)]); }, leave() { depth--; }});
        highlightTree(tree, highlighter, (from, to, tag) => paint.push([bytes(from), bytes(to), tag]));
        for (let i = 1; i <= state.doc.lines; ++i) {
            const {from, to} = state.doc.line(i), fold = foldable(state, from, to);
            lines.push([bytes(from), bytes(to), getIndentation(state, from), fold && [bytes(fold.from), bytes(fold.to)]]);
        }
        let previous;
        for (let pos = 0; pos <= logical.length; pos += logical.codePointAt(pos) > 65535 ? 2 : 1) {
            const sources = state.languageDataAt('autocomplete', pos);
            assert.equal(sources.length, 1);
            const answers = [false, true].map(explicit => {
                const result = sources[0](new CompletionContext(state, pos, explicit));
                if (!result) return null;
                assert.equal(result.to, undefined);
                const opts = result.options;
                if (!optionSets.has(opts)) optionSets.set(opts, digest(opts.map(o => [o.label, o.type, o.apply ?? null])));
                return [result.from === pos ? '=' : bytes(result.from), optionSets.get(opts)];
            });
            if (JSON.stringify(answers) !== previous) queries.push([bytes(pos), ...answers]);
            previous = JSON.stringify(answers);
        }
        return {tree: digest(nodes), paint: digest(paint), lines, queries};
    }
    for (const [dialect, support] of [['css', css()], ['less', less()], ['scss', sass()], ['sass', sass({indented: true})]]) {
        const indented = dialect === 'sass', variable = {css: '--tone', less: '@tone', scss: '$tone', sass: '$tone'}[dialect];
        function replay(name, body, fromText, insert, stored = false) {
            const sep = stored ? '\n' : '\r\n';
            const prefix = stored ? '/*😀*/\r' : '/*😀*/';
            const lines = [prefix, ...(indented ? ['a', `  ${variable}: red`, ...body] : ['a {', `  ${variable}: red;`, ...body, '}']),
                ...(indented ? ['b', `  color: ${variable}`] : ['b {', `  color: var(${variable});`, '}'])];
            const input = lines.join(sep);
            const initial = EditorState.create({doc: Text.of(lines), extensions: support});
            const logical = initial.doc.toString(), at = logical.indexOf(fromText);
            assert(at >= 0 && logical.lastIndexOf(fromText) === at, name);
            const change = (state, remove, text) => state.update({changes: {from: at, to: at + remove.length, insert: text}}).state;
            const broken = change(initial, fromText, insert), repaired = change(broken, insert, fromText);
            const before = capture(initial, stored), after = capture(broken, stored);
            assert.deepEqual(capture(repaired, stored), before);
            const from = Buffer.byteLength(logical.slice(0, at).replaceAll('\n', sep));
            const remove = fromText.replaceAll('\n', sep), replacement = insert.replaceAll('\n', sep);
            const raw = Buffer.from(input), end = from + Buffer.byteLength(remove);
            assert.equal(raw.subarray(from, end).toString(), remove);
            assert.equal(raw.subarray(0, from).toString() + replacement + raw.subarray(end).toString(),
                broken.doc.toString().replaceAll('\n', sep));
            console.log(JSON.stringify({dialect, name, stored, input, from, remove, insert: replacement, before, after}));
        }
        const tail = indented ? '' : ';';
        for (const [name, good, bad] of [
            ['stray brace', 'red', '}'], ['empty paren', 'red', ')'], ['empty bracket', 'red', ']'],
            ['unfinished call', 'fn(x)', 'fn('], ['unfinished URL', 'url(x)', 'url('],
            ['unfinished group', '(x)', '('], ['two missing closers', 'fn((x))', 'fn((x'],
            ['missing operand and closer', 'fn(x + y)', 'fn(x + '], ['variable argument', 'var(--tone)', 'var(-'],
        ]) replay(name, [`  width: ${good}`], `width: ${good}`, `width: ${bad}`);
        replay('two errors before next declaration', [`  width: calc(1 + 2)${tail}`, `  height: 2px${tail}`], '1 + 2)', '] + ');
        replay('unfinished selector name', [`  --new: blue${tail}`], ': blue', '');
        replay('stored CR and unfinished string', [`  content: "x"${tail}`, `  height: 1px${tail}`], '"x"', '"x', true);
        if (dialect === 'less') replay('subscript in call', ['  width: foo(@rules[x][y]);'], 'x][y])', 'x[y)');
        if (dialect === 'sass' || dialect === 'scss') replay('missing map value and group closer', [`  width: (one: (2px))${tail}`], '(2px))', '(');
        if (indented) replay('dedent into unfinished call', ['  width: fn(x)', '    color: red', '  z: 1'], 'x)\n    ', 'x\n ');
    }
} finally { rmSync(scratch, {recursive: true, force: true}); }
