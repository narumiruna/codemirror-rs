// Run with Node 22.14 or later and a directory of pinned npm archives.
// JSONL goes to stdout. The loader checks all SHA-512 pins before import.
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectInput, projectedOffsets} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'expected a directory of pinned npm archives');
const scratch = mkdtempSync(join(tmpdir(), 'cm-go-recovered-services.'));
try {
    const {load, pins, installed} = pinnedModules(resolve(process.argv[2]), scratch);
    const {go} = await load('@codemirror/lang-go');
    const {CompletionContext} = await load('@codemirror/autocomplete');
    const {forceParsing, getIndentation, IndentContext, indentUnit, syntaxTree} = await load('@codemirror/language');
    const {EditorState} = await load('@codemirror/state');
    for (const name of installed.keys()) {
        const {version, integrity} = pins.get(name);
        console.error(`${name} ${version}: verified ${integrity}`);
    }

    const extensions = [go(), EditorState.tabSize.of(8), indentUnit.of('    ')];
    const open = doc => EditorState.create({doc, extensions});

    function snapshot(state, source, pos, service) {
        const {units, byteAt} = projectedOffsets(source);
        const view = {state, dispatch(spec) { this.state = this.state.update(spec).state; }};
        assert(forceParsing(view, units, 5000));
        state = view.state;
        const tree = syntaxTree(state);
        assert.equal(tree.length, units);
        let recovered = false;
        tree.iterate({enter(node) { recovered ||= node.type.isError; }});
        const info = {pos: byteAt(pos), recovered};
        if (service === 'completion') {
            const [fixed, local] = state.languageDataAt('autocomplete', pos, -1);
            info.completion = [false, true].map(explicit => {
                const context = new CompletionContext(state, pos, explicit);
                const a = fixed(context), b = local(context);
                return [a ? byteAt(a.from) : null,
                    b ? [byteAt(b.from), b.options.map(o => [o.label, o.type])] : null];
            });
        } else {
            info.indentation = [{}, {simulateBreak: pos}, {simulateBreak: pos, simulateDoubleBreak: true}]
                .map(options => getIndentation(new IndentContext(state, options), pos));
        }
        return [state, info];
    }

    function replay(name, marked, service) {
        const [before, after] = marked.split('|');
        let source = before + after;
        let pos = projectedOffsets(before).units;
        let [state, info] = snapshot(open(source), source, pos, service);
        console.log(JSON.stringify({name, source, ...info}));

        const dot = service === 'completion';
        const opener = source.indexOf('{');
        if (!dot) assert(opener >= 0 && opener < before.length);
        const at = dot ? pos : projectedOffsets(source.slice(0, opener)).units;
        for (const [step, remove, insert] of [
            [dot ? 'insert dot' : 'delete opener', dot ? '' : '{', dot ? '.' : ''],
            ['restore', dot ? '.' : '', dot ? '' : '{'],
        ]) {
            const to = at + remove.length;
            assert.equal(state.sliceDoc(at, to), remove);
            const {byteAt} = projectedOffsets(source);
            const change = [byteAt(at), byteAt(to), insert];
            const transaction = state.update({changes: {from: at, to, insert}});
            pos = transaction.changes.mapPos(pos, 1);
            source = projectInput(source, transaction);
            [state, info] = snapshot(transaction.state, source, pos, service);
            assert.deepEqual(info, snapshot(open(source), source, pos, service)[1]);
            console.log(JSON.stringify({name: `${name}: ${step}`, change, ...info}));
        }
    }

    replay('dot after package name', 'package café|\r\nvar global = 1\r\nfunc run(value int) {}\r\n', 'completion');
    replay('dot after variable declaration name', '// 😀\nvar count| = 1\nvar next = count\n', 'completion');
    replay('dot after type declaration name', 'type Count| int\nvar next Count\n', 'completion');
    replay('dot after function declaration name', 'func run|(value int) {\n\tuse(value)\n}\n', 'completion');
    replay('dot starting an unfinished selector', 'func run(value int) {\n\tuse(value|)\n}\n', 'completion');
    replay('dot inside a numeric literal', 'func run(value int) {\n\tuse(1|)\n}\n', 'completion');
    replay('closing line of a block with a missing opener', 'func f() {use(1\n  )\n|}', 'indentation');
    replay('closing line with tabs and CRLF', '\tfunc f() /* 猫😀 */ {use(1\r\n\t  )\r\n|\t}', 'indentation');
    replay('end of the last statement', 'func f() {use(1\n  )|\n}', 'indentation');
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
