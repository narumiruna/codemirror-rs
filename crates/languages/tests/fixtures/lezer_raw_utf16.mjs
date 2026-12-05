// Run with Node and a directory of SHA-512-pinned npm archives.
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'usage: node lezer_raw_utf16.mjs <archive directory>');
const scratch = mkdtempSync(join(tmpdir(), 'lezer-raw-utf16.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {lezerLanguage} = await load('@codemirror/lang-lezer');
    const {parser} = await load('@lezer/lezer');
    const {IterMode, NodeProp} = await load('@lezer/common');
    const {getStyleTags, tags} = await load('@lezer/highlight');
    const tagNames = new Map(Object.entries(tags).map(([name, tag]) => [tag, name]));
    const grammarRows = parser.nodeSet.types.map(type => [
        type.id, type.name, type.isTop, type.isError, type.isSkipped, type.isAnonymous,
        type.prop(NodeProp.closedBy) ?? null, type.prop(NodeProp.openedBy) ?? null,
        type.prop(NodeProp.group) ?? null,
        getStyleTags({type, matchContext: () => false})?.tags.map(tag => tagNames.get(tag)) ?? null,
    ]);
    console.log(JSON.stringify({grammarRows}));

    const snapshot = (parser, source, strict, at) => {
        const nodes = [];
        let depth = 0;
        try {
            parser.configure({strict}).parse(source).iterate({
                mode: IterMode.IgnoreMounts,
                enter(node) {
                    nodes.push([depth++, node.type.id, node.name, at(node.from), at(node.to), node.type.isError]);
                },
                leave() { depth--; },
            });
            return {nodes};
        } catch (error) {
            const match = /^No parse at (\d+)$/.exec(error.message);
            if (!match) throw error;
            return {offset: at(Number(match[1]))};
        }
    };
    for (const [name, source, valid, unitOnly = false] of [
        // A backslash lets the literal DFA consume one arbitrary unit.
        ['escaped lone high in literal', "@top Main { '\\\uD800' @digit+ }\n@external propSource p from 'src'", true, true],
        ['escaped lone low in literal', "/* 😀 */ @top Main { 'é😀\\\uDC00' }\n@local tokens { Word { @asciiLetter+ } }", true, true],
        ['unescaped lone low ends line comment', "// 😀\uDC00\r\n@top Main { 'ok' }", false, true],
        ['unescaped lone high rejects block comment', "/* \uD800 */ @top Main { 'ok' }", false, true],
        ['lone surrogate after a keyword', "@top\uD800 Main { 'ok' }", false, true],
        ['keyword must match the whole token', "@topé Main { 'ok' }", false],
        ['bad token after lone surrogate and pair', "@top Main { '😀\\\uD800' = }", false, true],
        ['missing closer at EOF', "// 😀\n@top Main { 'a\\\uD800'", false, true],
        ['UTF-8 control with raw CR and CRLF', "// é😀\rignored\r\n@top Main { '名😀' @digit+ }\n@external propSource p from 'src'", true],
        ['UTF-8 error after pair', "@top Main { 'é😀' = }", false],
        ['empty input', '', true],
    ]) {
        const unit = {};
        for (const strict of [false, true]) {
            const key = strict ? 'strict' : 'recovering';
            unit[key] = snapshot(parser, source, strict, n => n);
            assert.deepEqual(unit[key], snapshot(lezerLanguage.parser, source, strict, n => n), name);
        }
        assert.equal('nodes' in unit.strict, valid, name);
        if (valid) assert.ok(unit.strict.nodes.every(row => !row[5]), name);
        const input = unitOnly ? {units: source.split('').map(ch => ch.charCodeAt(0))} : {source, byte: {
            strict: snapshot(parser, source, true, n => Buffer.byteLength(source.slice(0, n))),
            recovering: snapshot(parser, source, false, n => Buffer.byteLength(source.slice(0, n))),
        }};
        console.log(JSON.stringify({name, ...input, unit}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
