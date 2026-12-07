// node stylesheet_recovery.mjs <pinned archive directory> > stylesheet_recovery.jsonl
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';
import {projectedOffsets} from '../../../parity-tests/tests/fixtures/editor_line_offsets.mjs';

const scratch = mkdtempSync(join(tmpdir(), 'stylesheet-recovery-'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch, {offline: true});
    const {EditorState} = await load('@codemirror/state');
    const {ensureSyntaxTree, getIndentation, foldable} = await load('@codemirror/language');
    const {CompletionContext} = await load('@codemirror/autocomplete');
    const {css, cssLanguage} = await load('@codemirror/lang-css');
    const {less} = await load('@codemirror/lang-less');
    const {sass} = await load('@codemirror/lang-sass');
    const extensions = {css: css(), styles: [cssLanguage.configure({top: 'Styles'}), css().support],
        less: less(), scss: sass(), sass: sass({indented: true})};
    globalThis.document = {body: {style: {height: '', width: ''}}};

    function snapshot(state, source) {
        const {byteAt, units} = projectedOffsets(source);
        const tree = ensureSyntaxTree(state, units, 5000);
        const nodes = [], lines = [], probes = [];
        let depth = 0;
        const positions = new Set();
        tree.iterate({enter(n) {
            nodes.push([n.name, byteAt(n.from), byteAt(n.to), depth++]);
            if (n.type.isError) { positions.add(n.from); positions.add(n.to); }
        }, leave() { depth--; }});
        for (let i = 1; i <= state.doc.lines; i++) {
            const {from, to} = state.doc.line(i), fold = foldable(state, from, to);
            lines.push([byteAt(from), byteAt(to), getIndentation(state, from), fold && [byteAt(fold.from), byteAt(fold.to)]]);
        }
        for (const m of state.doc.toString().matchAll(/height|width|color|red|var\(|url\(|fn\(|:\s+(?=[;)\n])/g)) {
            positions.add(m.index + m[0].length);
        }
        for (const pos of [...positions].sort((a, b) => a - b)) {
            const [complete] = state.languageDataAt('autocomplete', pos);
            probes.push([byteAt(pos), ...[false, true].map(explicit => {
                const r = complete(new CompletionContext(state, pos, explicit));
                if (!r) return null;
                let hash = 2166136261;
                for (const o of r.options) for (const byte of Buffer.from(`${o.label}\0${o.type}\0${o.apply ?? ''}\n`))
                    hash = Math.imul(hash ^ byte, 16777619);
                return [byteAt(r.from), r.to == null ? null : byteAt(r.to), r.options.length, hash >>> 0];
            })]);
        }
        return {nodes, lines, probes};
    }
    function replay(dialect, template, intact, broken) {
        const make = doc => EditorState.create({doc, extensions: extensions[dialect]});
        const [head, tail] = template.split('§');
        const source = head + intact + tail, edited = head + broken + tail;
        const state = make(source), pos = projectedOffsets(head).units;
        const change = (state, del, insert) => state.update({changes: {from: pos, to: pos + projectedOffsets(del).units, insert}}).state;
        const after = change(state, intact, broken);
        const before = snapshot(state, source), draft = snapshot(after, edited);
        assert.deepEqual(snapshot(make(edited), edited), draft);
        assert.deepEqual(snapshot(change(after, broken, intact), source), before);
        console.log(JSON.stringify({dialect, source, at: Buffer.byteLength(head), intact, broken, before, draft}));
    }
    // css_terminal_operand.rs replays the same missing operand at EOF.
    for (const size of [65536, 65537]) {
        const tree = cssLanguage.parser.configure({top: 'Styles'}).parse('width: 2px +'.padEnd(size));
        const errors = [];
        tree.iterate({enter(n) { if (n.type.isError) errors.push([n.node.parent.name, n.from, n.to]); }});
        assert.deepEqual(errors, [['BinaryExpression', size, size]]);
    }
    for (const dialect of ['css', 'styles', 'less', 'scss', 'sass']) {
        const indented = dialect === 'sass';
        const head = dialect === 'styles' ? '' : indented ? '.box\r\n  ' : '.box {\r\n  ';
        const end = dialect === 'styles' || indented ? '' : ';\r\n}';
        const template = '/*猫😀*/\r\n' + head + 'color: §' + (indented ? '' : ';') + '\r\n  height: 2px' + end;
        for (const [good, bad] of [['var(--tone)', 'var('], ['url("icon")', 'url("icon"'], ['url(icon)', 'url(icon'],
            ['fn((1px))', 'fn((1px'], ['red', ''], ['2px', ')]'], ['2px', 'fn(1px + , 2px * )']]) replay(dialect, template, good, bad);
    }
    replay('less', '.box {\n  width: §;\n  height: 2px;\n}', '@theme[key][x]', '@theme[key[x');
    replay('less', '.box {\n  §\n}', 'width: @theme[key]; color: @other[key];', 'width: @theme[key; color: @other[key + ;');
    replay('scss', '.box {\n  §\n  color: red;\n}', 'width: 1px + 2px; height: 1px * 2;', 'width: 1px + ; height: 1px * ;');
    replay('sass', '.box\n  §\n.tail\n  color: red', 'width: 1px\n  height: 2px', 'width: fn((1px\n   height: 2px\n  color: ');
    replay('css', '/*猫😀*/\r\n.猫😀[\r\n /*前😀*/\r\n §] {\r\n  color: red;\r\n  width: 2px;\r\n}\r\nb { height: 3px; }', '名😀', '');
    // Older byte repairs either rejected these errors or chose a local tree.
    for (const selector of ['a[][]', 'a[], b[]', 'a:is([])', '@supports selector(a[])', 'a[svg|]',
        'a[=]', 'a[title=]', 'a[][title=]', 'a[title=x z][]', '? a[]', 'a[] )', 'a[(][]', 'a['])
        replay('css', '§ {}', 'a', selector);
    for (const [template, good, bad] of [['@keyframes x { § {} }', 'from', 'a[]'], ['a§', ' {}', '[]'],
        ['a§', ' {}', '[];'], ['a§ { ? color:red; width:2px; }', '[id]', '[]']]) replay('css', template, good, bad);
    for (const [template, good, bad] of [['a[§] { color:red; } width:2px;', 'id', ''],
        ['color: red !important§width: 4px; color: var(--tone height: 2px;', '; ', ' '],
        ...['+', 'calc(2px +', 'calc(2px + ) *'].map(value => ['width: §; height: 2px;', '2px', value]),
        ...['margin: 1px ] 2px', 'margin: ]'].flatMap(margin => ['color: var( /*😀*/ ', '--tone /*😀*/ '].map(value => [margin + '; §; width: 4px;', 'color: red', value]))])
        replay('styles', template, good, bad);
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
