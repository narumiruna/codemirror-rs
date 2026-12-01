// Run from the repository root with Node and the local npm archive directory.
import assert from 'node:assert/strict';
import {mkdtempSync, realpathSync, rmSync, symlinkSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide the directory of local npm archives');
const root = mkdtempSync(join(realpathSync(tmpdir()), 'wast-delimiter-indent.'));
const path = process.env.PATH;
try {
    symlinkSync('/usr/bin/tar', join(root, 'tar'));
    symlinkSync('/usr/bin/gzip', join(root, 'gzip'));
    process.env.PATH = root; // Only archive extraction is allowed. No curl fallback.
    const {load} = pinnedModules(resolve(process.argv[2]), root);
    const {NodeProp} = await load('@lezer/common');
    const {wastLanguage: stock} = await load('@codemirror/lang-wast');
    const {Compartment, EditorState} = await load('@codemirror/state');
    const {IndentContext, getIndentation, indentNodeProp, indentUnit} = await load('@codemirror/language');
    const role = NodeProp.closedBy.add({Keyword: ['Keyword']});
    const configured = stock.configure({props: [role]});
    const emptyRole = stock.configure({props: [NodeProp.closedBy.add({Keyword: []})]});
    const explicit = stock.configure({props: [role, indentNodeProp.add({Module: () => 21})]});
    const continued = stock.configure({props: [role, indentNodeProp.add({Keyword: cx => cx.continue() + 1})]});
    const slot = new Compartment();
    const make = (source, config) => EditorState.create({doc: source, extensions: [slot.of(config),
        EditorState.tabSize.of(8), indentUnit.of('   ')]});

    function measure(name, state, source, config, specs, expected) {
        assert.equal(state.doc.toString(), source.replace(/\r\n?/g, '\n'));
        const byte = [0];
        let units = 0, bytes = 0;
        for (const [part] of source.matchAll(/\r\n|[\s\S]/gu)) {
            units += part === '\r\n' ? 1 : part.length;
            bytes += Buffer.byteLength(part);
            byte[units] = bytes;
        }
        const queries = specs.map(spec => {
            const {line, offset = 0, breakAt, double = false, override} = spec;
            const pos = state.doc.line(line).from + offset;
            const simulateBreak = breakAt === 'query' ? pos : breakAt;
            const column = getIndentation(new IndentContext(state, {simulateBreak, simulateDoubleBreak: double,
                overrideIndentation: override == null ? undefined : start => start === 0 ? override : -1}), pos);
            return {position: byte[pos], simulateBreak: byte[simulateBreak], double, override, column};
        });
        assert.deepEqual(queries.map(q => q.column), expected, name);
        console.log(JSON.stringify({name, source, config, queries}));
    }
    function sample(name, source, config, language, specs, expected) {
        measure(name, make(source, language), source, config, specs, expected);
    }
    const first = {line: 1, offset: 3}, second = {line: 2}, third = {line: 3};
    const mixed = '\tbegin  "😀"\r\n  0\r  end\r\n';
    const state = make(mixed, configured);
    measure('mixed endings, tabs, alignment, and closer', state, mixed, 'role', [first, second, third,
        {...third, breakAt: 'query', double: true}, {...second, breakAt: 7},
        {...second, override: 4}, {...third, override: 4}], [15, 15, 8, 15, 11, 11, 4]);
    const edited = '\tbegin  "😀"\r\n  0\r  1\r\n';
    const from = state.doc.line(3).from + 2;
    const next = state.update({changes: {from, to: from + 3, insert: '1'}}).state;
    measure('edit removes the matching closer', next, edited, 'role', [third], [15]);
    measure('retained state still has the closer', state, mixed, 'role', [third], [8]);
    const reset = next.update({effects: slot.reconfigure(stock)}).state;
    measure('reconfigure back to the catalog parser', reset, edited, 'stock', [second, third], [0, 0]);
    sample('skipped line comment does not align', '  begin ;; note\n  0\n end', 'role', configured,
        [second, third], [5, 2]);
    sample('skipped block comment before same-line argument', '  begin  (; note ;) 0\n end', 'role', configured,
        [first, second], [9, 2]);
    sample('tab after opener is not an ASCII space', '  begin\t0\n end', 'role', configured, [second], [2]);
    sample('same-line closer can supply alignment', '  begin  end', 'role', configured,
        [first, {line: 1, offset: 7}, {line: 1, offset: 8, breakAt: 'query', double: true}], [9, 2, 5]);
    sample('empty role still indents but never closes', mixed, 'empty', emptyRole, [second, third], [15, 15]);
    sample('explicit strategy has precedence', mixed, 'explicit', explicit, [second, third], [21, 21]);
    sample('keyword strategy continues into delimiter fallback', mixed, 'continue', continued, [first, second], [16, 15]);
    sample('stock App strategy still wins in the configured Module', 'begin (module\n  0\n)\nend',
        'role', configured, [second, third, {line: 4}], [3, 0, 0]);
} finally {
    if (path === undefined) delete process.env.PATH;
    else process.env.PATH = path;
    rmSync(root, {recursive: true, force: true});
}
