// Run with Node and a directory of SHA-512-pinned npm archives.
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide a directory of pinned npm archives');
const scratch = mkdtempSync(join(tmpdir(), 'cpp-stored-crlf-services.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {cppLanguage} = await load('@codemirror/lang-cpp');
    const {EditorState, Text, Compartment} = await load('@codemirror/state');
    const {closeBrackets, insertBracket} = await load('@codemirror/autocomplete');
    const {foldable, syntaxTree} = await load('@codemirror/language');
    const {highlightTree, styleTags, tags} = await load('@lezer/highlight');
    const configured = cppLanguage.configure({props: [styleTags({LineComment: tags.keyword, Identifier: tags.tagName})]});
    const paintTags = new Map([[tags.lineComment, 'lineComment'], [tags.keyword, 'keyword'], [tags.tagName, 'tagName']]);
    const snapshot = (source, stored, extensions = cppLanguage) => EditorState.create({
        doc: stored ? Text.of(source.split('\n')) : source,
        extensions: [extensions, stored ? EditorState.lineSeparator.of('\n') : []],
    });
    function offsets(source, stored) {
        const bytes = [0], units = [];
        units[0] = 0;
        let byte = 0;
        for (const [part] of source.matchAll(stored ? /[^]/gu : /\r\n|[^]/gu)) {
            // A fold end can split a surrogate pair, which has no UTF-8 boundary.
            if (part.length === 2 && (stored || part !== '\r\n')) bytes.push(null);
            bytes.push(byte += Buffer.byteLength(part));
            units[byte] = bytes.length - 1;
        }
        return {bytes, units};
    }
    function firstFold(state, source, stored) {
        const {bytes} = offsets(source, stored);
        const line = state.doc.line(1);
        const fold = foldable(state, line.from, line.to);
        if (!fold || bytes[fold.to] === null) return null;
        return [bytes[fold.from], bytes[fold.to]];
    }
    function paint(state, source, stored) {
        const {bytes} = offsets(source, stored);
        const spans = [];
        highlightTree(syntaxTree(state), {
            style: styles => styles.map(tag => paintTags.get(tag)).filter(Boolean).join(' '),
        }, (from, to, label) => spans.push([bytes[from], bytes[to], label]));
        return spans;
    }
    for (const tail of ['  猫', '🧪']) {
        const broken = `/* header 😀\r\n${tail}\r\n`;
        const source = broken + '*/';
        const at = Buffer.byteLength(broken);
        for (const stored of [false, true]) {
            const base = snapshot(source, stored);
            const from = offsets(source, stored).units[at];
            const edited = base.update({changes: {from, to: from + 2}}).state;
            const restored = edited.update({changes: {from, insert: '*/'}}).state;
            const before = firstFold(base, source, stored);
            const after = firstFold(edited, broken, stored);
            assert.deepEqual(after, firstFold(snapshot(broken, stored), broken, stored));
            assert.deepEqual(firstFold(restored, source, stored), before);
            assert.deepEqual(after, stored ? [2, at - 2] : tail === '🧪' ? null : [2, at - 5]);
            console.log(JSON.stringify({kind: 'fold', source, stored, at, before, after}));
        }
    }
    for (const stored of [false, true]) {
        const source = '// 🧪 note\r\nint item;\n';
        const slot = new Compartment();
        const base = snapshot(source, stored, slot.of(configured));
        const index = source.indexOf(stored ? '\n' : '\r');
        const at = Buffer.byteLength(source.slice(0, index));
        const insert = '猫';
        const changed = source.slice(0, index) + insert + source.slice(index);
        const edited = base.update({changes: {from: offsets(source, stored).units[at], insert}}).state;
        const reset = edited.update({effects: slot.reconfigure(cppLanguage)}).state;
        const before = paint(base, source, stored), after = paint(edited, changed, stored);
        assert.deepEqual(after, paint(snapshot(changed, stored, configured), changed, stored));
        assert.deepEqual(before.map(([, , label]) => label), ['keyword', 'tagName']);
        assert.equal(before[0][1], at);
        console.log(JSON.stringify({kind: 'paint', source, stored, at, insert, before, after, reset: paint(reset, changed, stored)}));
    }
    for (const stored of [false, true]) {
        const source = 'auto s = u8R"tag(🧪\r\n )tag";\nint item;';
        const base = snapshot(source, stored, [cppLanguage, closeBrackets()]);
        const nl = source.indexOf('\n');
        const offsetsToProbe = [stored ? nl : nl - 1, nl + 1, source.length];
        const {units, bytes} = offsets(source, stored);
        const cases = offsetsToProbe.map(index => {
            const at = Buffer.byteLength(source.slice(0, index));
            const state = base.update({selection: {anchor: units[at]}}).state;
            const transaction = insertBracket(state, '"');
            const changes = [];
            transaction?.changes.iterChanges((from, to, _fromB, _toB, insert) => {
                changes.push([bytes[from], bytes[to], insert.toString()]);
            });
            return [at, transaction ? changes : null];
        });
        const end = Buffer.byteLength(source);
        assert.deepEqual(cases.map(([, changes]) => changes), [null, null, [[end, end, '\"\"']]]);
        console.log(JSON.stringify({kind: 'quote', source, stored, cases}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
