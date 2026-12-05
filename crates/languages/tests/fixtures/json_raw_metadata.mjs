// Run with Node and a directory of SHA-512-pinned npm archives.
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'usage: node json_raw_metadata.mjs <archive directory>');
const scratch = mkdtempSync(join(tmpdir(), 'json-raw-metadata.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {parser: raw} = await load('@lezer/json');
    const {jsonLanguage} = await load('@codemirror/lang-json');
    const {NodeProp} = await load('@lezer/common');
    const {getStyleTags, tags} = await load('@lezer/highlight');
    const {foldNodeProp, indentNodeProp, languageDataProp} = await load('@codemirror/language');
    const tagNames = new Map(Object.entries(tags).map(([name, tag]) => [tag, name]));
    const rows = parser => parser.nodeSet.types.map(type => [
        type.id, type.name, type.isTop, type.isError, type.isSkipped, type.isAnonymous,
        type.prop(NodeProp.closedBy) ?? null,
        type.prop(NodeProp.openedBy) ?? null,
        type.prop(NodeProp.isolate) ?? null,
        getStyleTags({type})?.tags.map(tag => tagNames.get(tag)) ?? null,
        Boolean(type.prop(foldNodeProp)), Boolean(type.prop(indentNodeProp)),
        Boolean(type.prop(languageDataProp)),
    ]);
    console.log(JSON.stringify({raw: rows(raw), stock: rows(jsonLanguage.parser)}));

    const snapshot = (source, at, strict) => {
        const nodes = [];
        try {
            raw.configure({strict}).parse(source).iterate({enter(node) {
                nodes.push([node.type.id, at(node.from), at(node.to)]);
            }});
            return {nodes};
        } catch (error) {
            const match = /^No parse at (\d+)$/.exec(error.message);
            if (!match) throw error;
            return {offset: at(Number(match[1]))};
        }
    };
    for (const [name, source, unitOnly = false] of [
        ['nested with raw line breaks', ' \r\n{"م😀": ["éא", -2.5e3, true, false, null, {}],\r"二": []}\n\t'],
        ['missing colon after astral key', '\r\n{"名😀" 1, "ب": "א"}'],
        ['missing closer', '["א😀", {"é": false}'],
        ['whitespace only', ' \r\n\r\t'],
        ['lone surrogates', '{"\uD800": ["א\uDC00", true]}', true],
    ]) {
        const unit = strict => snapshot(source, n => n, strict);
        const byte = strict => snapshot(source, n => Buffer.byteLength(source.slice(0, n)), strict);
        console.log(JSON.stringify({name,
            ...(unitOnly ? {units: source.split('').map(ch => ch.charCodeAt(0))} : {source,
                byte: byte(false), strictByte: byte(true)}),
            unit: unit(false), strictUnit: unit(true),
        }));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
