// node crates/languages/tests/fixtures/java_unit_indent.mjs <local npm archives>
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local npm archives');
const archives = resolve(process.argv[2]);
const scratch = mkdtempSync(join(tmpdir(), 'java-unit-indent-'));
const units = text => text.split('').map(ch => ch.charCodeAt(0));

try {
    const {load, pins} = pinnedModules(archives, scratch);
    // Missing archives must not trigger a download in the shared loader.
    for (const {name, version} of pins.values()) {
        const file = join(archives, name.replace('/', '__'), `${name.split('/').at(-1)}-${version}.tgz`);
        assert(existsSync(file), `missing offline archive: ${file}`);
    }
    assert.equal(pins.get('@codemirror/lang-java').version, '6.0.2');
    const {javaLanguage} = await load('@codemirror/lang-java');
    const {jsonLanguage} = await load('@codemirror/lang-json');
    const {Compartment, EditorState, Prec, Text} = await load('@codemirror/state');
    const {NodeProp} = await load('@lezer/common');
    const {forceParsing, getIndentation, IndentContext, indentNodeProp, indentUnit, language, syntaxTree} =
        await load('@codemirror/language');
    const {insertNewlineAndIndent} = await load('@codemirror/commands');
    const settings = [EditorState.tabSize.of(8), EditorState.lineSeparator.of('::'), indentUnit.of('   ')];

    function complete(state) {
        const view = {state, dispatch(tr) { this.state = tr.state; }};
        assert(forceParsing(view, state.doc.length, 5000));
        assert.equal(syntaxTree(view.state).length, state.doc.length);
        return view.state;
    }

    for (const top of ['Program', 'ClassContent']) {
        const stock = javaLanguage.configure({top});
        const terms = stock.parser.nodeSet.types.filter(type => type.prop(indentNodeProp)).map(type => type.id);
        console.log(JSON.stringify({top, terms}));
        const wrap = (body, unfinished = false) => Text.of(top === 'Program' ?
            ['class A {', ...body, ...(unfinished ? [] : ['}'])] : body);
        const create = (doc, extension = stock) => complete(EditorState.create({doc, extensions: [settings, extension]}));
        for (const [name, body, splits, unfinished] of [
            ['aligned exact units', ['\tvoid m() {  f("é😀", h(  1,', '\t  2));',
                '\t  g( /* 🦀\r', ' \t b */', '\t  );', '\t}'],
                [['😀', 1], ['🦀', 1], 'h(', ['  2', 0], ['\t  );', 3], ['\t}', 1]]],
            ['switch and cases', ['\tvoid m() {', '\t   switch (n) {', '\t   case 0:',
                '\t      caseName();', '\t   default:', '\t      { f();', '\t      }', '\t   }', '\t}'],
                [['\t   case', 0], ['\t   default', 4], ['caseName', 0], ['\t   }', 4]]],
            ['continuations', ['\tvoid m() {', '\t   label:', '\t   f();', '\t   if (ready)', '\t      f();',
                '\t   else', '\t   { f(); }', '\t   try', '\t   {work(); }', '\t   catch (E e) { f(); }',
                '\t   finally { f(); }', '\t   while (ready)', '\t   { f(); }', '\t}'],
                [['else', 0], ['{work', 0], ['catch', 0], ['finally', 0], ['while (ready)', 13]]],
            ['incomplete call', ['\tvoid m() {', '\t   f(  "😀\ud800",', '\t'], ['f(', '"😀\ud800",'], true],
            ['alignment after lone low surrogate', ['\tvoid m() {', '\t   f(  \udc00, h(  1,', '\t  2));', '\t}'],
                [['\udc00', 0], 'h(', ['  2', 0]]],
            ['empty gap', ['\tvoid m() {', '\t   f(  );', '\t}'], ['f(  ']],
        ]) {
            const doc = wrap(body, unfinished);
            const state = create(doc);
            const source = doc.toString();
            const columns = Array.from({length: doc.length + 1}, (_, pos) => getIndentation(state, pos));
            const queries = splits.flatMap(marker => {
                const [text, delta] = Array.isArray(marker) ? marker : [marker, marker.length];
                const from = source.indexOf(text);
                assert(from >= 0, `${name}: missing ${text}`);
                const pos = from + delta;
                return [false, true].map(simulateDoubleBreak => [pos, simulateDoubleBreak,
                    getIndentation(new IndentContext(state, {simulateBreak: pos, simulateDoubleBreak}), pos)]);
            });
            const starts = new Set(body.map((_, i) => doc.line(i + (top === 'Program' ? 2 : 1)).from));
            const reference = new IndentContext(state, {overrideIndentation: from => starts.has(from) ? 17 : -1});
            const overridden = [...starts].map(pos => [pos, getIndentation(reference, pos)]);
            let enter;
            if (name === 'empty gap') {
                const at = queries[0][0];
                const view = {state: state.update({selection: {anchor: at}}).state, dispatch(tr) { view.state = tr.state; }};
                assert(insertNewlineAndIndent(view));
                enter = [at, view.state.doc.toJSON().map(units), view.state.selection.main.head];
            }
            console.log(JSON.stringify({top, name, lines: doc.toJSON().map(units), columns, queries, overridden, enter}));
        }

        const doc = wrap(['\tvoid m() {', '\t   f(  "😀", 1', '\t   );', '\t   /* 🦀', '\t      b */', '\t}']);
        const source = doc.toString();
        const selectedAt = source.indexOf('😀') + 1;
        const editAt = source.indexOf('f(') + 2;
        const insert = '"🦀",';
        const queries = [0, selectedAt, editAt, doc.lineAt(source.indexOf(');')).from,
            source.indexOf('b */'), source.lastIndexOf('\t}'), source.indexOf('m() {') + 5];
        const trace = [];
        const poison = stock.configure({props: [indentNodeProp.add(type => type.name === 'Block' ?
            () => assert.fail('superseded Java indentation rule ran') : undefined)]});
        const replaced = poison.configure({props: [
            indentNodeProp.add(type => type.name === 'Block' ? cx => {
                trace.push([cx.node.from, cx.node.to, cx.pos, cx.state.selection.main.head]);
                return cx.continue() + 7;
            } : undefined),
            NodeProp.closedBy.add(type => type.name === '(' ? [']'] : undefined),
        ]});
        const removed = poison.configure({props: [indentNodeProp.add(type => ['Block', 'BlockComment'].includes(type.name) ?
            null : undefined)]});
        const slot = new Compartment();
        const original = create(doc, slot.of([stock, poison]));
        const install = (state, extensions) => complete(state.update({effects: slot.reconfigure(extensions)}).state);
        const configured = install(original, [replaced, poison]);
        const selected = configured.update({selection: {anchor: selectedAt}}).state;
        assert.equal(syntaxTree(selected), syntaxTree(configured));
        const edited = complete(selected.update({changes: {from: editAt, insert}}).state);
        assert.notEqual(syntaxTree(edited), syntaxTree(selected));
        const result = {top, name: 'winning and retained', lines: doc.toJSON().map(units), queries,
            selectedAt, editAt, insert: units(insert)};
        for (const [key, state, winner, probes = queries] of [
            ['stock', original, stock], ['configured', configured, replaced], ['selected', selected, replaced],
            ['edited', edited, replaced, queries.map(pos => pos >= editAt ? pos + insert.length : pos)],
            ['removed', install(selected, [removed, poison]), removed],
            ['shadowed', install(selected, [stock, replaced]), stock],
            ['other', install(selected, [poison, Prec.high(jsonLanguage)]), jsonLanguage, [0, queries.at(-1)]],
            ['retained', selected, replaced], ['original', original, stock],
        ]) {
            assert.equal(state.facet(language), winner);
            result[key] = [probes.map(pos => getIndentation(state, pos)), trace.splice(0)];
            assert.equal(result[key][1].length > 0, winner === replaced, `${top}: ${key}`);
        }
        assert.deepEqual(result.original, result.stock);
        assert.deepEqual(result.retained, result.selected);
        assert.notDeepEqual(result.configured[0], result.stock[0]);
        assert.equal(result.stock[0][4], null); // Stock BlockComment stops the search.
        assert.notEqual(result.removed[0][4], null); // Clearing the prop enables ancestor fallback.
        assert.notEqual(result.configured[0][3], result.stock[0][3]); // Configured closedBy no longer matches ')'.
        console.log(JSON.stringify(result));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
