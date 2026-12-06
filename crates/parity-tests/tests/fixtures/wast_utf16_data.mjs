// Run with Node and the directory of SHA-512-pinned npm archives.
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'usage: node wast_utf16_data.mjs <pinned archive directory>');
const archives = resolve(process.argv[2]);
const scratch = mkdtempSync(join(tmpdir(), 'wast-utf16-data-'));
const units = text => Array.from({length: text.length}, (_, i) => text.charCodeAt(i));
try {
    const {pins, load} = pinnedModules(archives, scratch);
    for (const {name, version} of pins.values()) {
        const file = `${name.split('/').at(-1)}-${version}.tgz`;
        const archive = join(archives, name.replace('/', '__'), file);
        assert(existsSync(archive), `missing offline archive: ${archive}`);
    }
    const {Compartment, EditorState, Prec, Text} = await load('@codemirror/state');
    const {defineLanguageFacet, ensureSyntaxTree, languageDataProp, sublanguageProp} = await load('@codemirror/language');
    const {jsonLanguage} = await load('@codemirror/lang-json');
    const {wastLanguage} = await load('@codemirror/lang-wast');
    const mark = scope => ({scope});
    const root = defineLanguageFacet(mark('root-default'));
    const sub = defineLanguageFacet(mark('sub-default'));
    const replace = defineLanguageFacet();
    let nodes = [];
    const rules = sublanguageProp.add({Module: [
        {type: 'extend', facet: sub, test(node, state) {
            const text = state.doc.sliceString(node.from, node.to);
            const literal = node.name === 'String' || node.name === 'LineComment';
            nodes.push([node.name, node.from, node.to, literal ? units(text) : []]);
            return (node.name === 'Keyword' && text === 'module' && state.selection.main.head === 0)
                || (node.name === 'String' && text.includes('🦀'))
                || (node.name === 'LineComment' && text.includes('\uD800'));
        }},
        {type: 'replace', facet: replace, test: node => node.name === 'Keyword'},
        {type: 'extend', facet: sub, test(node) {
            assert.notEqual(node.name, 'Keyword', 'the first match stops the search');
            return false;
        }},
    ]});
    const withRoot = facet => languageDataProp.add(type => type.isTop ? facet : undefined);
    const configured = wastLanguage.configure({props: [rules, withRoot(root)]});
    const noRoot = configured.configure({props: [withRoot(null)]});
    const emptyRoot = configured.configure({props: [withRoot(defineLanguageFacet())]});
    const inactive = wastLanguage.configure({props: [sublanguageProp.add({Module: [{
        type: 'replace', facet: replace, test() { assert.fail('inactive WAST rule executed'); },
    }]})]});
    const handles = {configured, noRoot, emptyRoot, inactive, json: jsonLanguage};
    const parser = new Compartment(), extras = new Compartment();
    const lines = [';; 🦀\uD800', '(module (func) (data "a🦀"))'];
    let state = EditorState.create({doc: Text.of(lines), extensions: [
        EditorState.lineSeparator.of('::'), parser.of([]), extras.of([]),
        root.of(mark('root-low')), Prec.high(root.of(mark('root-high'))), sub.of(mark('sub-input')),
        wastLanguage.data.of(mark('stock-input')), jsonLanguage.data.of(mark('json-input')),
    ]});
    let retained;
    for (const [step, options] of [
        ['both sides', {install: ['configured']}],
        ['selection only', {head: 1}],
        ['replacement input', {replacement: true}],
        ['distinct handles', {install: ['configured', 'configured', 'inactive', 'json']}],
        ['JSON wins', {install: ['configured', 'inactive', ['json', 'high']]}],
        ['no root facet', {install: ['noRoot', 'configured', 'json']}],
        ['empty root facet', {install: ['emptyRoot'], head: 0}],
        ['edited text', {removeLone: true}],
        ['retained state', {retained: true}],
    ]) {
        if (options.retained) {
            state = retained;
        } else {
            const effects = [];
            if (options.install) effects.push(parser.reconfigure(options.install.map(item => typeof item === 'string'
                ? handles[item] : Prec.high(handles[item[0]]))));
            if (options.replacement) effects.push(extras.reconfigure(replace.of(mark('replace-input'))));
            const lone = state.doc.toString().indexOf('\uD800');
            state = state.update({effects, selection: options.head == null ? undefined : {anchor: options.head},
                changes: options.removeLone ? {from: lone, to: lone + 1} : undefined}).state;
        }
        const doc = state.doc;
        assert(ensureSyntaxTree(state, doc.length, 5000));
        const input = doc.sliceString(0);
        const module = input.indexOf('module'), func = input.indexOf('func');
        const quote = input.indexOf('"'), closeQuote = input.lastIndexOf('"');
        const positions = step === 'both sides' ? [
            0, 4, doc.line(2).from - 1, doc.line(2).from, module, module + 6, func + 1,
            quote, quote + 3, quote + 4, closeQuote + 1, doc.length,
        ] : [4, module, func + 1, quote + 3];
        const probes = positions.flatMap(pos => [-1, 1, 0].map(side => {
            assert.equal(nodes.length, 0);
            const data = state.languageDataAt('scope', pos, side);
            const trace = nodes;
            nodes = [];
            return {pos, side, data, trace};
        }));
        const output = {step, ...options, head: state.selection.main.head, probes};
        if (step === 'both sides') {
            output.lines = lines.map(units);
            retained = state;
        }
        console.log(JSON.stringify(output));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
