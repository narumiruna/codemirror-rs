// node crates/parity-tests/tests/fixtures/go_utf16_indent.mjs <local-archive-root>
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local npm archives');
const archives = resolve(process.argv[2]);
const scratch = mkdtempSync(join(tmpdir(), 'go-utf16-indent-'));
const units = text => Array.from({length: text.length}, (_, i) => text.charCodeAt(i));

try {
    const {pins, load} = pinnedModules(archives, scratch);
    // Require local inputs before the loader checks the SHA-512 pins.
    for (const {name, version} of pins.values()) {
        const file = join(archives, name.replace('/', '__'), `${name.split('/').at(-1)}-${version}.tgz`);
        assert(existsSync(file), `missing offline archive: ${file}`);
    }
    const {goLanguage} = await load('@codemirror/lang-go');
    const {EditorState, Text} = await load('@codemirror/state');
    const {forceParsing, getIndentation, IndentContext, indentNodeProp, indentUnit} = await load('@codemirror/language');
    const {insertNewlineAndIndent} = await load('@codemirror/commands');
    const configured = goLanguage.configure({props: [indentNodeProp.add(type => {
        if (type.name === 'Block') return cx => cx.baseIndent + 9;
        if (type.name === 'BlockComment') return null;
    })]});
    for (const [name, lines, enter, splits = [], configure = false] of [
        ['blocks and continuation', ['package p', '\tfunc f() {', '\t   label:', '\t   x := 1 +', '    2', '\t   if x > 0 &&', '    y {', '\t      f()', '\t   } else {', '\t      g()', '\t   }', '\t}'], '1 +', ['&&', ['{', 1], ['} else', 0]]],
        ['same-line block alignment', ['package p', '\tfunc f() {  g()', ' x()', '\t}'], 'g()', [['{', 1], ['\t}', 0]]],
        ['switch and select', ['package p', '  func f(x int) {', '    switch x {', '    case 1:', '      f()', '    default:', '      g()', '    }', '    select {', '    case <-c:', '      f()', '    default:', '    }', '  }'], 'case 1:', [['    case 1', 0], ['    default', 4], 'select {']],
        ['parameters', ['package p', '\tfunc f(  a int,', '  b string,', '  ) {', '\t}'], 'a int,', [['f(', 2], ['  )', 0]]],
        ['arguments and brackets', ['package p', '  func f() {', '    g(  1,', '    2,', '    )', '    _ = a[  1:', '    2]', '  }'], '1:', ['1,', ['    )', 4], 'a[']],
        ['Unicode and stored geometry', ['package p', '\tfunc f() {', '\t   g(`é🦀\ud800\r\nq`, h(  1,', '    2,', '    ))', '\t}'], '1,', [['🦀', 1], ['\r\n', 1], ['    ))', 5]]],
        ['skipped and unknown comment indentation', ['package p', '  func f() {', '    g( /*a', '      b*/', '    )', '  }'], ['b*/', 1]],
        ['same-line empty delimiter gap', ['package p', '  func f() {', '    g(  )', '  }'], ['g(  ', 3], [['g(  ', 3]]],
        ['incomplete call', ['package p', '  func f() {', '    g(  1,', '  '], '1,', [['g(', 2]]],
        ['configured override and removal', ['package p', '  func f() {', '    /* a', '      b */', '  }'], ['b */', 1], [], true],
    ]) {
        const doc = Text.of(lines);
        const source = doc.toString();
        const position = spec => {
            const [marker, delta] = Array.isArray(spec) ? spec : [spec, spec.length];
            const at = source.indexOf(marker);
            assert(at >= 0, `${name}: missing ${JSON.stringify(marker)}`);
            return at + delta;
        };
        const at = position(enter);
        const view = {
            state: EditorState.create({doc, selection: {anchor: at}, extensions: [
                EditorState.tabSize.of(8), EditorState.lineSeparator.of('::'), indentUnit.of('   '),
                configure ? configured : goLanguage,
            ]}),
            dispatch(tr) { view.state = tr.state; },
        };
        assert(forceParsing(view, doc.length, 5000));
        const state = view.state;
        const columns = Array.from({length: doc.length + 1}, (_, pos) => getIndentation(state, pos));
        const queries = splits.flatMap(marker => {
            const pos = position(marker);
            return [false, true].map(simulateDoubleBreak => [pos, simulateDoubleBreak,
                getIndentation(new IndentContext(state, {simulateBreak: pos, simulateDoubleBreak}), pos)]);
        });
        const starts = new Set(lines.map((_, i) => doc.line(i + 1).from));
        const reference = new IndentContext(state, {overrideIndentation: from => starts.has(from) ? 11 : -1});
        const overridden = lines.map((_, i) => getIndentation(reference, doc.line(i + 1).from));
        assert(insertNewlineAndIndent(view));
        const newline = {at, lines: view.state.doc.toJSON().map(units), head: view.state.selection.main.head};
        console.log(JSON.stringify({name, lines: lines.map(units), configure, columns, queries, overridden, newline}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
