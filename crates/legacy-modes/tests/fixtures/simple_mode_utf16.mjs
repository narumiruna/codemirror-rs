// Capture with: node crates/legacy-modes/tests/fixtures/simple_mode_utf16.mjs <archive directory>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {dirname, join, resolve} from 'node:path';
import {pathToFileURL} from 'node:url';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'supply a directory of pinned npm archives');
const scratch = mkdtempSync(join(tmpdir(), 'legacy-simple-mode.'));
try {
    const {install, load} = pinnedModules(resolve(process.argv[2]), scratch);
    const root = dirname(install('@codemirror/legacy-modes').path);
    const mode = name => import(pathToFileURL(join(root, 'mode', `${name}.js`)));
    const {factor} = await mode('factor');
    const {wast} = await mode('wast');
    const {nsis} = await mode('nsis');
    const {simpleMode} = await mode('simple-mode');
    const {StringStream} = await load('@codemirror/streamparser');
    const factory = simpleMode({start: [
        {regex: /(?<head>..)(!)/, token: ['string', 'punctuation']},
        {regex: /(?<half>.)(.)(\?)/, token: match => {
            assert.equal(match.groups.half.length, 1);
            return [match[0].codePointAt(0) > 0xFFFF ? 'tag' : 'attribute'];
        }},
        {regex: /😀+x/, token: 'keyword'},
        {regex: /🦀+x/u, token: 'atom'},
        {regex: /(?:😀)+y/, token: 'builtin'},
        {regex: /\{/, indent: true},
        {regex: /.{2}z$/, dedent: true},
    ]});
    for (const [name, parser, source] of [
        ['factor', factor, '123😀456 plain'],
        ['factor', factor, '123é456 plain'],
        ['factor', factor, 'M: 😀 éx'],
        ['wast', wast, 'v128😀load v128Xload v128.load'],
        ['wast', wast, '(module ;; 😀 comment)'],
        ['nsis', nsis, '123😀456'],
        ['factory', factory, '😀! Zé!'],
        ['factory', factory, '😀? Aé?'],
        ['factory', factory, '😀x 😀😀x 🦀🦀x 😀😀y'],
        ['factory', factory, '{'],
    ]) {
        const stream = new StringStream(source, 4, 2);
        const state = parser.startState(2);
        const tokens = [];
        const byteTokens = [];
        let start = 0, representable = true;
        while (!stream.eol()) {
            stream.start = stream.pos;
            const style = parser.token(stream, state) ?? null;
            assert.ok(stream.pos > stream.start);
            tokens.push([stream.start, stream.pos, style]);
            if (start !== stream.start && tokens.at(-2)[2] !== style) representable = false;
            if (!(source.codePointAt(stream.pos - 1) > 0xffff)) {
                byteTokens.push([Buffer.byteLength(source.slice(0,start)), Buffer.byteLength(source.slice(0,stream.pos)), style]);
                start = stream.pos;
            }
        }
        const indents = ['😀z', 'éz', ')'].map(text => parser.indent(state, text, {unit: 2}));
        console.log(JSON.stringify({name, source, tokens, byteTokens:representable ? byteTokens : null, indents}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
