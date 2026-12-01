// node crates/parity-tests/tests/fixtures/autocomplete_structured_text.mjs <archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide the directory of local npm archives');
const scratch = mkdtempSync(join(tmpdir(), 'autocomplete-structured-text-'));
try {
    const {load, pins} = pinnedModules(resolve(process.argv[2]), scratch);
    const {EditorState, Text} = await load('@codemirror/state');
    const {CompletionContext, completeFromList} = await load('@codemirror/autocomplete');
    for (const [name, version] of [['@codemirror/state', '6.7.6'], ['@codemirror/autocomplete', '6.20.4']]) {
        const pin = pins.get(name);
        assert.equal(pin.version, version);
        console.log(JSON.stringify({kind: 'pin', name, version, integrity: pin.integrity}));
    }

    const labels = ['x\r\nyz', 'xq'];
    const complete = completeFromList(labels);
    for (const [name, doc, separator, lineNumber, prefix, pattern] of [
        ['prebuilt lone CR with default facet', ['top', '🦀 x\ry', 'tail'], null, 2, '🦀 x\ry', 'x\\ry'],
        ['parsed LF retains the preceding CR', 'é x\r\ny', '\n', 1, 'é x\r', 'x\\r'],
        ['prebuilt LF retains the preceding CR', ['é x\r', 'y'], null, 1, 'é x\r', 'x\\r'],
        ['custom separator retains an embedded CRLF at the caret', 'top🦀::é x\r\ny🦀::tail', '🦀::', 2, 'é x\r', 'x\\r'],
        ['custom separator retains an embedded CRLF in the prefix', 'top🦀::é x\r\ny🦀::tail', '🦀::', 2, 'é x\r\ny', 'x\\r\\ny'],
        ['custom separator ends a line with content CR', 'top🦀::é x\r🦀::y', '🦀::', 2, 'é x\r', 'x\\r'],
        ['stored LF bounds the next line', ['é x\r', 'y'], null, 2, 'y', 'x\\r\\ny'],
        ['default parsing and explicit fallback', 'top\ré x\r\ny ', null, 3, 'y ', 'y'],
    ]) {
        const state = EditorState.create({
            doc: typeof doc === 'string' ? doc : Text.of(doc),
            extensions: separator === null ? [] : EditorState.lineSeparator.of(separator),
        });
        const line = state.doc.line(lineNumber);
        assert.ok(line.text.startsWith(prefix), name);
        const pos = line.from + prefix.length;
        // Use the flattened Text for byte offsets, not sliceDoc's configured output separator.
        const source = state.doc.toString();
        const byteAt = at => Buffer.byteLength(source.slice(0, at));
        const match = new CompletionContext(state, pos, false).matchBefore(new RegExp(pattern));
        const list = [false, true].map(explicit => {
            const result = complete(new CompletionContext(state, pos, explicit));
            return result ? [byteAt(result.from), result.options.map(({label}) => label)] : null;
        });
        console.log(JSON.stringify({name, doc, separator, source, at: byteAt(pos), pattern, labels,
            match: match && [byteAt(match.from), byteAt(match.to), match.text], list}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
