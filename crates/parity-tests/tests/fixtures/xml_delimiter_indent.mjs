// Replay: node xml_delimiter_indent.mjs <offline SHA-512 archive root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets, projectInput} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

assert.ok(process.argv[2], 'supply the offline archive root');
const scratch = mkdtempSync(join(tmpdir(), 'xml-delimiter-indent-'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {xmlLanguage} = await load('@codemirror/lang-xml');
    const {Compartment, EditorState} = await load('@codemirror/state');
    const {IndentContext, getIndentation, indentNodeProp} = await load('@codemirror/language');
    const {NodeProp} = await load('@lezer/common');
    const closedBy = NodeProp.closedBy.add({AttributeName: ['AttributeValue']});
    const before = [
        '  <root',
        '\tmode="😀',
        '    first"',
        '    next',
        '      =',
        '      "second"',
        '  >',
        '    <leaf flag = "on"/>',
        '  </root>',
    ].join('\r\n');

    for (const [mode, props] of [
        ['stock', []],
        ['value-closer', [closedBy]],
        ['empty-list', [NodeProp.closedBy.add({AttributeName: []})]],
        ['explicit-indent', [closedBy, indentNodeProp.add({Attribute: cx => cx.continue() + 11})]],
    ]) {
        const language = props.length ? xmlLanguage.configure({props}) : xmlLanguage;
        const slot = new Compartment();
        const stock = EditorState.create({doc: before, extensions: slot.of(xmlLanguage)});
        const initial = stock.update({effects: slot.reconfigure(language)}).state;
        const from = initial.doc.toString().indexOf('😀');
        const updated = initial.update({changes: {from, to: from + '😀'.length, insert: '名'}});
        const steps = [
            [before, initial],
            [projectInput(before, updated), updated.state],
        ].map(([doc, state]) => {
            const {byteAt} = projectedOffsets(doc);
            const text = state.doc.toString();
            const queries = [];
            function probe(name, needle, offset = 0, simulate = null) {
                const start = text.indexOf(needle);
                assert.ok(start >= 0, needle);
                const pos = start + offset;
                const cx = new IndentContext(state, simulate === null ? {} : {
                    simulateBreak: pos,
                    simulateDoubleBreak: simulate === 'double',
                });
                queries.push({name, at: byteAt(pos), simulate, column: getIndentation(cx, pos)});
            }
            probe('outside the attribute', '\tmode', 1);
            probe('aligned continuation inside a value', '    first');
            probe('unaligned continuation before equals', '      =');
            probe('unaligned closing value', '      "second"');
            probe('double break suppresses closing alignment', '      "second"', 0, 'double');
            probe('aligned closing value in a self-closing tag', ' = "on"', 2);
            probe('single break at the aligned value', ' = "on"', 3, 'single');
            probe('end of opening tag', '  >');
            probe('closing element', '  </root>');
            return {doc, queries};
        });
        const {byteAt} = projectedOffsets(before);
        const edit = [byteAt(from), byteAt(from + '😀'.length), '名'];
        console.log(JSON.stringify({mode, edit, steps}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
