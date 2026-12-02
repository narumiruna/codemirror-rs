// Capture: node crates/legacy-modes/tests/fixtures/pug_declaration_initializers.mjs <archive directory>
// The pinned mode constructs functions to check syntax. It never calls them.
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {dirname, join, resolve} from 'node:path';
import {pathToFileURL} from 'node:url';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'supply a directory of pinned npm archives');
const archives = resolve(process.argv[2]);
const scratch = mkdtempSync(join(tmpdir(), 'legacy-pug-declarations.'));
try {
    const {pins, install, load} = pinnedModules(archives, scratch);
    for (const name of ['@codemirror/legacy-modes', '@codemirror/streamparser']) {
        const file = `${name.split('/').at(-1)}-${pins.get(name).version}.tgz`;
        const archive = join(archives, name.replace('/', '__'), file);
        assert.ok(existsSync(archive), `missing local archive: ${archive}`);
    }
    const root = dirname(install('@codemirror/legacy-modes').path);
    const {pug} = await import(pathToFileURL(join(root, 'mode', 'pug.js')));
    const {StringStream} = await load('@codemirror/streamparser');
    const attr = body => `p(data=function(){ ${body} } title=label)`;
    const editable = init => `| prefix 🧪\r\np(data=function(){ const value${init}; }\r\n  title=label)\r\nspan(hidden)`;
    for (const [id, source, hasTitle] of [
        ['const', attr('const value;'), false],
        ['const-initialized', attr('const value = 1;'), true],
        ['const-first', attr('const first, last = 1;'), false],
        ['const-middle', attr('const first = 0, middle, last = 1;'), false],
        ['const-last', attr('const first = 0, last /* no value */;'), false],
        ['const-list', attr('const first = 0, last /* init */ = 1;'), true],
        ['var-let-simple', attr('var first; let last;'), true],
        ['let-object', attr('let {key};'), false],
        ['let-object-default', attr('let {key = 1};'), false],
        ['let-object-initialized', attr('let {key = 1} = obj;'), true],
        ['var-array', attr('var [value];'), false],
        ['var-array-default', attr('var [value = 0];'), false],
        ['var-array-initialized', attr('var [value = 0] = list, spare;'), true],
        ['var-list-pattern', attr('var first = 0, [last];'), false],
        ['const-empty-pattern', attr('const {};'), false],
        ['for-const', attr('for (const value; ; ) {}'), false],
        ['for-const-initialized', attr('for (const value = 1; ; ) {}'), true],
        ['for-let-pattern', attr('for (let [value]; ; ) {}'), false],
        ['for-of-const', attr('for (const value of values) {}'), true],
        ['for-of-pattern', attr('for (const [value = 0] of values) {}'), true],
        ['for-in-pattern', attr('for (let {key} in values) {}'), true],
        ['for-await-of-pattern', 'p(data=(async function(){ for await (const [value] of values) {} }) title=label)', true],
        ['loop-body', attr('for (const value of values) { const inner; }'), false],
        ['nested-block', attr('if (condition) { const value; }'), false],
        ['object-method', attr('return {get(){ const value; }};'), false],
        ['initializer-property', attr('var value = {var: 1, const: 2};'), true],
        ['edit-invalid', editable(''), false],
        ['edit-valid', editable(' = 1'), true],
    ]) {
        const state = pug.startState(2);
        const attributes = [];
        let offset = 0;
        for (const segment of source.split(/(?<=\n)/)) {
            const line = segment.replace(/\r?\n$/, '');
            const stream = new StringStream(line, 4, 2);
            while (!stream.eol()) {
                stream.start = stream.pos;
                const style = pug.token(stream, state);
                assert.ok(stream.pos > stream.start && stream.pos <= line.length, id);
                if (style === 'attribute') {
                    const byte = index => offset + Buffer.byteLength(line.slice(0, index));
                    attributes.push([byte(stream.start), byte(stream.pos)]);
                }
            }
            offset += Buffer.byteLength(segment);
        }
        const title = Buffer.byteLength(source.slice(0, source.indexOf('title')));
        assert.equal(attributes.some(([from, to]) => from === title && to === title + 5), hasTitle, id);
        console.log(JSON.stringify({id, source, attributes}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
