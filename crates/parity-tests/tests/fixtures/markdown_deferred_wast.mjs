// node markdown_deferred_wast.mjs <offline-archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local npm archives');
const scratch = mkdtempSync(join(tmpdir(), 'markdown-deferred-wast-'));
const units = text => text.split('').map(unit => unit.charCodeAt(0));
const span = ({from, to}) => [from, to];
try {
    const {pins, installed, load} = pinnedModules(resolve(process.argv[2]), scratch, {offline: true});
    const {EditorState, Text} = await load('@codemirror/state');
    const {LanguageDescription, LanguageSupport, ParseContext, defineLanguageFacet, ensureSyntaxTree,
        forceParsing, sublanguageProp, syntaxTree} = await load('@codemirror/language');
    const {markdown} = await load('@codemirror/lang-markdown');
    const {wastLanguage} = await load('@codemirror/lang-wast');
    const {IterMode, NodeProp} = await load('@lezer/common');
    console.log(JSON.stringify({packages: [...installed.keys()].sort().map(key => {
        const {name, version, integrity, commit} = pins.get(key);
        return {name, version, integrity, commit};
    })}));

    const trace = [];
    const sub = defineLanguageFacet({scope: 'sub'});
    const parser = wastLanguage.configure({strict: true, props: [
        sublanguageProp.add({Module: [{type: 'extend', facet: sub, test(node, state) {
            const text = state.sliceDoc(node.from, node.to);
            trace.push([node.name, node.from, node.to,
                ['Keyword', 'String', 'BlockComment'].includes(node.name) ? units(text) : []]);
            return node.name === 'String' || node.name === 'BlockComment'
                || (node.name === 'Keyword' && state.selection.main.head === 0);
        }}]}),
    ]});
    const lines = ['# 🦀\ud800', '', '> ```wast opts', '> (module (data "🦀")', '> (; note and units',
        '>  end ;) (func i32.const 0))', '> ```', '', 'p'.repeat(200), '', 'tail'];
    const mount = tree => {
        let result = null;
        tree.iterate({mode: IterMode.IgnoreMounts, enter(node) {
            if (node.name !== 'FencedCode') return;
            const child = node.tree?.prop(NodeProp.mounted);
            if (!child) return;
            assert.equal(result, null);
            result = {host: span(node), ranges: child.overlay.map(({from, to}) =>
                [node.from + from, node.from + to]), tree: child.tree};
        }});
        return result;
    };
    const scenario = () => {
        const attempts = [];
        const desc = LanguageDescription.of({name: 'WAST', load() {
            return new Promise((resolve, reject) => attempts.push({resolve, reject}));
        }});
        let context;
        const attachment = markdown({codeLanguages: word => {
            context = ParseContext.get();
            return word === 'wast' ? desc : null;
        }});
        const view = {state: EditorState.create({doc: Text.of(lines), extensions: [attachment,
            attachment.language.data.of({scope: 'markdown'}), parser.data.of({scope: 'wast'})]}),
        dispatch(spec) { this.state = this.state.update(spec).state; }};
        assert(mount(syntaxTree(view.state)), 'small baseline publishes during state creation');
        return {view, desc, attempts, handleRejection() {
            // The headless view has no parse worker to consume this promise.
            assert(context.scheduleOn);
            context.scheduleOn.catch(error => assert.equal(error.message, 'unavailable'));
            context.scheduleOn = null;
        }};
    };
    const publish = view => assert(forceParsing(view, view.state.doc.length, 1000));
    const snapshot = (step, state, previous) => {
        const code = mount(syntaxTree(state));
        const {host, ranges} = code ?? {};
        const root = code?.tree.type.name ?? '';
        const doc = state.sliceDoc();
        const positions = new Set([0]);
        if (ranges) {
            const origin = ranges[0][0];
            for (const [from, to] of ranges) {
                [from - 1, from, from + 1, to - 1, to, to + 1].forEach(at => positions.add(at));
            }
            for (const [text, offsets] of [['module', [0, 1]], ['"🦀"', [2]], ['(; note', [4]]]) {
                const at = doc.indexOf(text, origin);
                assert(at >= 0);
                for (const offset of offsets) positions.add(at + offset + origin);
            }
        }
        assert.equal(trace.length, 0, 'sublanguage tests run only for reads');
        const outcomes = [], ids = new Map();
        const probes = [...positions].sort((a, b) => a - b).map(pos => [pos, ...[-1, 0, 1].map(side => {
            const outcome = [state.languageDataAt('scope', pos, side), trace.splice(0)];
            const key = JSON.stringify(outcome);
            if (!ids.has(key)) ids.set(key, outcomes.push(outcome) - 1);
            return ids.get(key);
        })]);
        console.log(JSON.stringify({step, host, ranges, root, outcomes, probes,
            sameTree: previous ? code?.tree === previous.tree : undefined,
            regions: parser.findRegions(state).map(span)}));
        return code;
    };
    const {view, desc, attempts} = scenario();
    const first = view.state;
    const prefix = '# Shift 😀\n\n';
    console.log(JSON.stringify({lines: lines.map(units), prefix: units(prefix)}));
    snapshot('pending', first);
    const wait = desc.load();
    assert.equal(desc.load(), wait);
    view.dispatch({changes: {from: 0, insert: prefix}});
    const editedPending = view.state;
    snapshot('pending edit', editedPending);
    assert.equal(attempts.length, 1);
    attempts[0].resolve(new LanguageSupport(parser));
    await wait;
    assert.equal(mount(syntaxTree(editedPending)).tree.type.name, '');
    const preview = ensureSyntaxTree(editedPending, editedPending.doc.length, 1000);
    assert(preview);
    assert.equal(mount(syntaxTree(editedPending)).tree.type.name, '');
    publish(view);
    assert.equal(mount(preview).tree, mount(syntaxTree(view.state)).tree);
    const ready = snapshot('ready', view.state);
    view.dispatch({selection: {anchor: 1}});
    snapshot('selection only', view.state, ready);
    const near = {...view, state: view.state};
    near.dispatch({changes: {from: ready.host[1] + 2, insert: '!'}});
    publish(near);
    snapshot('short prefix', near.state, ready);
    view.dispatch({changes: {from: view.state.doc.length - 1, insert: '!'}});
    publish(view);
    const tail = snapshot('edited tail', view.state, ready);
    view.dispatch({changes: {from: 2, insert: '!'}});
    publish(view);
    const shifted = snapshot('shifted', view.state, tail);
    const zero = view.state.sliceDoc().indexOf('const 0') + 'const '.length;
    view.dispatch({changes: {from: zero, to: zero + 1, insert: '1'}});
    publish(view);
    snapshot('edited body', view.state, shifted);
    snapshot('retained pending', first);
    assert.equal(attempts.length, 1);

    const retry = scenario();
    const failed = retry.desc.load();
    retry.handleRejection();
    retry.attempts[0].reject(new Error('unavailable'));
    await assert.rejects(failed, /unavailable/);
    snapshot('failed', retry.view.state);
    assert.equal(retry.attempts.length, 1);
    const at = retry.view.state.sliceDoc().indexOf('const 0') + 'const '.length;
    retry.view.dispatch({changes: {from: at, to: at + 1, insert: '2'}});
    const retried = retry.view.state;
    snapshot('retry pending', retried);
    assert.equal(retry.attempts.length, 2);
    retry.view.dispatch({changes: {from: 0, to: retried.doc.length, insert: 'prose'}});
    retry.attempts[1].resolve(new LanguageSupport(parser));
    await retry.desc.load();
    await assert.rejects(failed, /unavailable/);
    publish(retry.view);
    snapshot('removed before ready', retry.view.state);
    const branch = {...retry.view, state: retried};
    publish(branch);
    snapshot('retry ready', branch.state);
    assert.equal(retry.attempts.length, 2);
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
