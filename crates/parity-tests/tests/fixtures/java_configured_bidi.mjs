// Run with Node and the full directory of local SHA-512-pinned npm archives.
// JSONL goes to stdout. The reference plugin runs without a DOM or a browser.
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectInput, projectedOffsets} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide the directory of local npm archives');
const archives = resolve(process.argv[2]);
const scratch = mkdtempSync(join(tmpdir(), 'java-configured-bidi.'));
try {
    const {load, pins, installed} = pinnedModules(archives, scratch);
    // Reject missing archives before the shared loader can attempt a download.
    for (const {name, version} of pins.values()) {
        const file = join(archives, name.replace('/', '__'), `${name.split('/').at(-1)}-${version}.tgz`);
        assert(existsSync(file), `missing offline archive: ${file}`);
    }
    const {javaLanguage} = await load('@codemirror/lang-java');
    const {parser} = await load('@lezer/java');
    const {NodeProp} = await load('@lezer/common');
    const {bidiIsolates, forceParsing} = await load('@codemirror/language');
    const {Compartment, EditorState} = await load('@codemirror/state');
    const {Direction, EditorView} = await load('@codemirror/view');
    for (const name of installed.keys()) {
        const {version, integrity} = pins.get(name);
        console.error(`${name} ${version}: verified ${integrity}`);
    }

    const rows = parser => parser.nodeSet.types.flatMap(type => {
        const isolate = type.prop(NodeProp.isolate);
        return isolate === undefined ? [] : [[type.name, isolate]];
    });
    assert.deepEqual(rows(javaLanguage.parser), rows(parser));
    const overrides = NodeProp.isolate.add(type => ({
        LineComment: null, // The pinned plugin ignores a falsy isolate property.
        StringLiteral: 'rtl',
        Identifier: 'ltr',
        ClassBody: 'auto',
        TextBlock: 'rtl',
    })[type.name]);
    const emit = row => console.log(JSON.stringify(row));
    emit({stock: rows(parser), configured: rows(javaLanguage.configure({props: [overrides]}).parser)});

    function marks(state, isolation, source, fragment) {
        const {units, byteAt} = projectedOffsets(source);
        const visible = fragment ? fragment.map(needle => {
            const text = state.doc.toString();
            const from = text.indexOf(needle);
            assert(from >= 0 && text.indexOf(needle, from + 1) < 0, needle);
            return {from, to: from + needle.length};
        }) : [{from: 0, to: units}];
        const plugin = isolation[0];
        const view = {
            state,
            textDirection: Direction.LTR,
            visibleRanges: visible,
            plugin: key => key === plugin ? value : null,
            dispatch(spec) { this.state = this.state.update(spec).state; },
        };
        assert(forceParsing(view, units, 5000));
        const value = plugin.create(view);
        const [sourceOfMarks] = view.state.facet(EditorView.bidiIsolatedRanges);
        const found = [];
        for (let mark = sourceOfMarks(view).iter(); mark.value; mark.next()) {
            const {class: name, attributes: {dir}, inclusive, bidiIsolate} = mark.value.spec;
            assert.equal(name, 'cm-iso');
            assert.equal(inclusive, true);
            assert.equal(bidiIsolate, {rtl: Direction.RTL, ltr: Direction.LTR, auto: null}[dir]);
            found.push([byteAt(mark.from), byteAt(mark.to), dir]);
        }
        return {source, visible: visible.map(({from, to}) => [byteAt(from), byteAt(to)]), marks: found};
    }

    for (const {name, top, strict = false, always, source, fragment, replace} of [
        {name: 'mixed endings, nested marks, and an edit', top: 'Program', always: true,
            source: '// banner 😀\r\nclass Demo {\r  String text = "אב😀"; // discard\r\n  char letter = \'z\';\n}\r\n',
            replace: ['אב😀', '鳥é']},
        {name: 'RTL line filtering', top: 'Program', always: false,
            source: '// ASCII-only banner far from the next line\r\nclass Demo {\r\n  String text = "אב😀"; // discard\r\n  char letter = \'z\';\r\n}\r\n'},
        {name: 'strict class members with a fragmented viewport', top: 'ClassContent', strict: true, always: true,
            source: '// banner 😀\r\nString text = """\r\n  אב 😀\r\n  """;\rString copy = text.toString();\n',
            fragment: ['אב 😀', 'text.toString']},
    ]) {
        const stock = javaLanguage.configure({top, strict});
        const configured = stock.configure({props: [overrides]});
        const isolation = bidiIsolates({alwaysIsolate: always});
        const slot = new Compartment();
        const initial = EditorState.create({doc: source, extensions: [slot.of(stock), isolation]});
        let state = initial.update({effects: slot.reconfigure(configured)}).state;
        let current = source;
        const stockMarks = marks(initial, isolation, source, fragment);
        const steps = [{configured: true, ...marks(state, isolation, source, fragment)}];
        assert.notDeepEqual(stockMarks.marks, steps[0].marks);
        if (replace) {
            const [remove, insert] = replace;
            const from = state.doc.toString().indexOf(remove);
            assert(from >= 0);
            const to = from + remove.length;
            const {byteAt} = projectedOffsets(current);
            const change = [byteAt(from), byteAt(to), insert];
            const tx = state.update({changes: {from, to, insert}});
            current = projectInput(current, tx);
            state = tx.state;
            steps.push({configured: true, change, ...marks(state, isolation, current, fragment)});
        }
        state = state.update({effects: slot.reconfigure(stock)}).state;
        steps.push({configured: false, ...marks(state, isolation, current, fragment)});
        assert.deepEqual(marks(initial, isolation, source, fragment), stockMarks);
        emit({name, top, strict, always, initial: stockMarks, steps});
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
