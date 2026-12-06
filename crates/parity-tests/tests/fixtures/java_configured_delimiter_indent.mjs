// node java_configured_delimiter_indent.mjs <local SHA-512-pinned archive root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide the directory of local npm archives');
const archives = resolve(process.argv[2]);
const scratch = mkdtempSync(join(tmpdir(), 'java-configured-delimiter-indent-'));
try {
    const {load, pins} = pinnedModules(archives, scratch, {offline: true});
    assert.equal(pins.get('@codemirror/lang-java').version, '6.0.2');
    assert.equal(pins.get('@lezer/java').version, '1.2.1');
    const {javaLanguage} = await load('@codemirror/lang-java');
    const {NodeProp} = await load('@lezer/common');
    const {Compartment, EditorState} = await load('@codemirror/state');
    const {IndentContext, getIndentation, indentNodeProp, indentUnit, syntaxTree} = await load('@codemirror/language');

    const body = '  void m() {\r\n    call(\r\n      "😀",\r    \t1\r\n    );\n    int[\r\n      ] item;\r\n  }\r\n';
    const roles = {'(': [']'], '[': [']']};
    for (const [top, strict, source, witness] of [
        ['Program', true, `class Café {\r\n${body}}\r\n`],
        ['ClassContent', false, body],
        ['ClassContent', false, '(E e) {\n a();\n} b();\n}', ['\n} b();', 2]],
        ['ClassContent', false, 'catch (É e) {\r\n a(); // 😀\r\n} finally { b(); }\r\n}', ['\r\n}', 12]],
    ]) {
        const stock = javaLanguage.configure({top, strict});
        const configured = stock.configure({props: [NodeProp.closedBy.add(roles)]});
        assert.deepEqual(stock.parser.nodeSet.types.find(row => row.name === '(').prop(NodeProp.closedBy), [')']);
        assert.equal(stock.parser.nodeSet.types.find(row => row.name === '[').prop(NodeProp.closedBy), undefined);
        for (const row of configured.parser.nodeSet.types) {
            assert.equal(row.prop(indentNodeProp), stock.parser.nodeSet.types[row.id].prop(indentNodeProp));
            if (Object.hasOwn(roles, row.name)) assert.deepEqual(row.prop(NodeProp.closedBy), roles[row.name]);
        }
        const compartment = new Compartment();
        const initial = EditorState.create({doc: source,
            extensions: [compartment.of(stock), indentUnit.of('  '), EditorState.tabSize.of(4)]});
        const updated = initial.update({effects: compartment.reconfigure(configured)}).state;
        const restored = updated.update({effects: compartment.reconfigure(stock)}).state;
        const tree = syntaxTree(initial).toString();
        assert.equal(tree.includes('⚠'), witness !== undefined);
        assert.equal(syntaxTree(updated).toString(), tree);
        assert.equal(syntaxTree(restored).toString(), tree);

        const {byteAt} = projectedOffsets(source);
        let recoveredNodes;
        if (witness) {
            recoveredNodes = [];
            let depth = 0, missingOpener = false;
            syntaxTree(updated).iterate({enter(node) {
                recoveredNodes.push([depth++, node.type.id, node.name, byteAt(node.from), byteAt(node.to)]);
                const error = node.node.firstChild;
                if (node.name === 'Block' && error?.type.isError && error.from === node.from && error.to === node.from)
                    missingOpener = true;
            }, leave() { depth--; }});
            assert(missingOpener, 'expected a Block with a zero-width missing opener');
        }
        const probes = [];
        for (let n = 1; n <= initial.doc.lines; n++) {
            const line = initial.doc.line(n);
            const positions = new Set([line.from, line.from + line.text.search(/\S|$/), line.to]);
            for (const pos of positions) {
                for (const mode of ['normal', 'break', 'double']) {
                    const options = mode === 'normal' ? {} : {simulateBreak: pos, simulateDoubleBreak: mode === 'double'};
                    const measure = state => getIndentation(new IndentContext(state, options), pos) ?? null;
                    const before = measure(initial), after = measure(updated);
                    assert.equal(measure(restored), before);
                    probes.push([byteAt(pos), mode, before, after]);
                }
            }
        }
        const normalAt = marker => {
            const index = source.lastIndexOf(marker);
            assert(index >= 0, marker);
            const offset = Buffer.byteLength(source.slice(0, index));
            return probes.find(([at, mode]) => at === offset && mode === 'normal').slice(2);
        };
        if (witness) {
            assert.deepEqual(normalAt(witness[0]), [witness[1], witness[1]]);
        } else {
            assert.deepEqual(normalAt('    );'), [4, 6]);
            assert.deepEqual(normalAt('      ]'), [6, 4]);
        }
        console.log(JSON.stringify({top, strict, source, probes, recoveredNodes}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
