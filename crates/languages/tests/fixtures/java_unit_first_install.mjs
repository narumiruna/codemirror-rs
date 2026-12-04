// node java_unit_first_install.mjs <local npm archives> > java_unit_first_install.jsonl
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local npm archives');
const archives = resolve(process.argv[2]);
const scratch = mkdtempSync(join(tmpdir(), 'java-unit-first-install-'));
try {
    const {load, pins} = pinnedModules(archives, scratch);
    for (const {name, version} of pins.values()) {
        const archive = join(archives, name.replace('/', '__'), `${name.split('/').at(-1)}-${version}.tgz`);
        assert(existsSync(archive), `missing offline archive: ${archive}`);
    }
    assert.equal(pins.get('@codemirror/state').version, '6.7.6');
    assert.equal(pins.get('@codemirror/lang-java').version, '6.0.2');
    const {Compartment, EditorState} = await load('@codemirror/state');
    const {language, syntaxTree} = await load('@codemirror/language');
    const {javaLanguage} = await load('@codemirror/lang-java');
    const {jsonLanguage} = await load('@codemirror/lang-json');
    const java = javaLanguage.configure({strict: true});
    const json = jsonLanguage.configure({strict: true});
    const parsers = {java, json, bare: []};
    const javaDoc = 'class A {}', jsonDoc = '[]';
    function run(from, to, preinstalled, doc, insert, hook = null) {
        const slot = new Compartment();
        const extensions = [slot.of(preinstalled ? [parsers[from], parsers[to]] : parsers[from])];
        if (hook === 'reject-change') extensions.push(EditorState.changeFilter.of(() => false));
        if (hook === 'read-state') extensions.push(EditorState.transactionFilter.of(tr => {
            void tr.state;
            return tr;
        }));
        const start = EditorState.create({doc, extensions});
        const startTree = syntaxTree(start);
        let phase = 'prepare', outcome;
        try {
            const tr = start.update({changes: insert === null ? undefined : {from: 0, to: doc.length, insert},
                effects: slot.reconfigure(parsers[to])});
            phase = 'state';
            const state = tr.state;
            assert.equal(state.facet(language), parsers[to]);
            outcome = {root: syntaxTree(state).topNode.name, resultDoc: state.doc.toString()};
        } catch (error) {
            const match = /^No parse at (\d+)$/.exec(error.message);
            if (!(error instanceof SyntaxError) || !match) throw error;
            outcome = {phase, offset: Number(match[1])};
        }
        assert.equal(start.doc.toString(), doc);
        assert.equal(syntaxTree(start), startTree);
        console.log(JSON.stringify({from, to, preinstalled, doc, insert, hook, ...outcome}));
    }
    for (const preinstalled of [false, true]) {
        for (const [from, to, doc, valid, invalid] of [
            ['json', 'java', jsonDoc, javaDoc, `${javaDoc} []`],
            ['java', 'json', javaDoc, jsonDoc, '[1, ]'],
        ]) {
            run(from, to, preinstalled, doc, valid);
            run(from, to, preinstalled, doc, invalid);
            run(from, to, preinstalled, doc, null);
            run(from, to, preinstalled, doc, valid, 'reject-change');
            run(from, to, preinstalled, doc, valid, 'read-state');
            run(from, to, preinstalled, doc, invalid, 'read-state');
        }
    }
    run('bare', 'java', false, jsonDoc, javaDoc);
    run('bare', 'java', false, jsonDoc, `${javaDoc} []`);
    run('bare', 'java', false, jsonDoc, javaDoc, 'read-state');
    run('bare', 'java', false, '', javaDoc);
    run('bare', 'java', false, '', `${javaDoc} []`);
    run('java', 'java', false, javaDoc, `${javaDoc} []`);
    assert.throws(() => EditorState.create({doc: jsonDoc, extensions: java}), SyntaxError);
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
