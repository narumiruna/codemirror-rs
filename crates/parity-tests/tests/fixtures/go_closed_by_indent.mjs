// Replay: node crates/parity-tests/tests/fixtures/go_closed_by_indent.mjs ARCHIVES
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectInput, projectedOffsets} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'expected a directory of pinned npm archives');
const scratch = mkdtempSync(join(tmpdir(), 'cm-go-closed-by-indent.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {goLanguage} = await load('@codemirror/lang-go');
    const {getIndentation, IndentContext, indentUnit, syntaxTree} = await load('@codemirror/language');
    const {Compartment, EditorState} = await load('@codemirror/state');
    const {NodeProp} = await load('@lezer/common');

    const configured = goLanguage.configure({props: [NodeProp.closedBy.add({
        '(': [], '[': ['}'], '{': [], VariableName: ['FieldName'],
    })]});
    const marked = '\tvar item Pair[\r\n\t\tOne,\r\n|\t]\r\n' +
        '\tfunc f(x int) {\r\n' +
        '\t\t服( /* 😀 */ 1,\r\n|\t\t\t2,\r\n|\t\t)\r\n' +
        '\t\tg( // comment\r\t\t\t1,\r|\t\t)\r' +
        '\t\tif x > 0 { f(2)\r\n|\t\t}\r\n' +
        '\t\tuse(0, obj.|member)\r\n\t}\r\n';
    const names = ['type argument closer', 'aligned argument', 'aligned call closer',
        'unaligned call closer', 'explicit block rule', 'selector field'];
    const source = marked.replaceAll('|', '');
    let at = 0;
    const probes = marked.split('|').slice(0, -1).map(text => (at += projectedOffsets(text).units));
    assert.equal(probes.length, names.length);

    function capture(state, raw, positions, labels = names, errors = 0) {
        const {units, byteAt} = projectedOffsets(raw);
        const tree = syntaxTree(state);
        assert.equal(tree.length, units);
        let found = 0;
        tree.iterate({enter(node) { if (node.type.isError) found++; }});
        assert.equal(found, errors, tree.toString());
        return positions.map((pos, i) => {
            const options = [{}, {simulateBreak: pos}, {simulateBreak: pos, simulateDoubleBreak: true},
                {overrideIndentation: () => 24}];
            return [labels[i], byteAt(pos), ...options.map(value => getIndentation(new IndentContext(state, value), pos))];
        });
    }

    const slot = new Compartment();
    const open = (doc, language) => EditorState.create({doc, extensions: [slot.of(language),
        EditorState.tabSize.of(8), indentUnit.of('    ')]});
    const stock = open(source, goLanguage);
    const custom = stock.update({effects: slot.reconfigure(configured)}).state;
    const before = capture(stock, source, probes);
    const afterConfigure = capture(custom, source, probes);
    for (const i of [0, 2, 3, 5]) assert.notEqual(afterConfigure[i][2], before[i][2], names[i]);
    for (const i of [1, 4]) assert.deepEqual(afterConfigure[i], before[i], names[i]);

    const from = custom.doc.toString().indexOf('服');
    const {byteAt} = projectedOffsets(source);
    const insert = 'café';
    const edit = [byteAt(from), byteAt(from + 1), insert];
    const tr = custom.update({changes: {from, to: from + 1, insert}});
    const edited = projectInput(source, tr);
    const shifted = probes.map(pos => tr.changes.mapPos(pos));
    const afterEdit = capture(tr.state, edited, shifted);
    assert.deepEqual(afterEdit, capture(open(edited, configured), edited, shifted));
    const restored = tr.state.update({effects: slot.reconfigure(goLanguage)}).state;
    const afterRestore = capture(restored, edited, shifted);
    assert.deepEqual(afterRestore, capture(open(edited, goLanguage), edited, shifted));
    assert.deepEqual(capture(stock, source, probes), before);
    assert.deepEqual(capture(custom, source, probes), afterConfigure);

    const incomplete = 'func f() use(1\n  )\n}';
    const recoveryProbes = [incomplete.indexOf('  )'), incomplete.indexOf('}')];
    const recoveryLabels = ['call closer within recovered block', 'block closer after missing opener'];
    const recoveryStock = open(incomplete, goLanguage);
    const recoveryCustom = recoveryStock.update({effects: slot.reconfigure(configured)}).state;
    const recovered = {
        source: incomplete,
        before: capture(recoveryStock, incomplete, recoveryProbes, recoveryLabels, 1),
        afterConfigure: capture(recoveryCustom, incomplete, recoveryProbes, recoveryLabels, 1),
    };
    assert.notEqual(recovered.afterConfigure[0][2], recovered.before[0][2]);
    assert.deepEqual(recovered.afterConfigure[1], recovered.before[1]);
    console.log(JSON.stringify({source, edit, edited, before, afterConfigure, afterEdit, afterRestore, recovered}));
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
