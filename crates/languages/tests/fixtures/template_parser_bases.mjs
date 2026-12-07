// node template_parser_bases.mjs target/cm-reference/archives
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';
const scratch = mkdtempSync(join(tmpdir(), 'cm-template-bases-'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch, {offline: true});
    const {Compartment, EditorState} = await load('@codemirror/state');
    const {LanguageSupport, syntaxTree, ensureSyntaxTree, foldable, getIndentation} = await load('@codemirror/language');
    const {highlightTree, tags} = await load('@lezer/highlight');
    const {NodeProp, IterMode} = await load('@lezer/common');
    const {json, jsonLanguage} = await load('@codemirror/lang-json');
    const {xmlLanguage} = await load('@codemirror/lang-xml');
    const {html} = await load('@codemirror/lang-html');
    const {angular} = await load('@codemirror/lang-angular');
    const {vue} = await load('@codemirror/lang-vue');
    const {jinja} = await load('@codemirror/lang-jinja');
    const {liquid} = await load('@codemirror/lang-liquid');
    const {php} = await load('@codemirror/lang-php');
    const {javascriptLanguage, localCompletionSource} = await load('@codemirror/lang-javascript');
    const {cssLanguage, cssCompletionSource} = await load('@codemirror/lang-css');
    const {CompletionContext} = await load('@codemirror/autocomplete');
    const base = html({nestedLanguages: [{tag: 'block', parser: xmlLanguage.parser}, {tag: 'script', attrs: a => a.type === 'x', parser: xmlLanguage.parser}],
        nestedAttributes: [{name: 'data-x', parser: xmlLanguage.parser}]});
    const units = text => text.split('').map(ch => ch.charCodeAt(0));
    const bounds = ({from, to}) => [from, to];
    for (const [kind, ext, child, doc, complete] of [
        ['php-program', php({plain:true,baseLanguage:jsonLanguage}), jsonLanguage,
            'echo 1; ?>["a<?php echo $x; ?>b",true]<?php echo 2;'],
        ['jinja-js', jinja({base: new LanguageSupport(javascriptLanguage)}), javascriptLanguage,
            '{{x}}let value = "\ud800{{y}}a"; val', localCompletionSource],
        ['liquid-css', liquid({base: new LanguageSupport(cssLanguage)}), cssLanguage,
            '{{x}}a { --theme: red; } {{y}}b { color:var(--th)', cssCompletionSource],
        ...[['html', base], ['angular', angular({base})], ['vue', vue({base})]].map(([k,e]) =>
            [k, e, xmlLanguage, '<div data-x="<a/>"/><script type=x><b>\udfff</b></script><block data-x="<d/>"><i>\n{{ x }}\n</i></block>']),
        ...[['jinja-html', jinja({base}), '{{x}}'], ['liquid-html', liquid({base}), '{{x}}'],
            ['php-html', php({baseLanguage: base.language}), '<?= $x ?>']].map(([k,e,g]) =>
            [k,e,xmlLanguage,`${g}<div data-x="<a>${g}b</a>"></div><script type=x><c>${g}d</c></script><i data-x="${g}<z/>${g}"></i>`]),
        ...[['jinja', jinja({base:json()}), '{{x}}'], ['liquid', liquid({base:json()}), '{{x}}'],
            ['php', php({baseLanguage:jsonLanguage}), '<?= $x ?>']].map(([k,e,g]) =>
            [k,e,jsonLanguage,`${g}{"k": [\n"\ud800${g}\udfff",${g}2\n]}${g}`]),
    ]) {
        const slot = new Compartment();
        const state = EditorState.create({doc, extensions: [slot.of(ext), child.data.of({probe: true})]});
        assert(ensureSyntaxTree(state, doc.length, 5000));
        const tree = syntaxTree(state);
        const mounts = [];
        function collect(tree, origin) { tree.iterate({mode:IterMode.IgnoreMounts, enter(node) {
            const m = node.tree?.prop(NodeProp.mounted);
            if (!m) return;
            const start = origin + node.from + (m.overlay?.[0].from ?? 0);
            if (m.tree.type !== child.parser.topNode) {collect(m.tree, start); return;}
            const nodes = [];
            m.tree.iterate({enter(n) {nodes.push([n.name, start+n.from, start+n.to]);}});
            mounts.push(nodes);
        }}); }
        collect(tree, 0);
        assert(mounts.length);
        mounts.sort((a,b) => a[0][1] - b[0][1]);
        const mask = s => Array.from({length: s.doc.length + 1}, (_,p) => [-1,0,1].map(side => Number(!!s.languageDataAt('probe',p,side).length)).join('')).join('');
        const active = mask(state);
        let changes;
        if (['html', 'angular', 'vue'].includes(kind)) {
            const stock = {html, angular, vue}[kind]();
            const off = state.update({effects: slot.reconfigure(stock)}).state;
            const pos = doc.indexOf('type=x') + 5;
            const edited = off.update({effects: slot.reconfigure(ext), changes: {from: pos, to: pos+1, insert: 'y'}}).state;
            changes = [mask(off), pos, mask(edited)];
        }
        let completion;
        if (complete) {
            const pos = doc.length - Number(kind === 'liquid-css');
            const result = complete(new CompletionContext(state, pos, true));
            assert(result);
            completion = [pos, result.from, result.options.filter(o => /^(value|--theme)$/.test(o.label)).map(o => o.label)];
            assert.equal(completion[2].length, 1);
        }
        let masked;
        if (kind === 'vue' || kind === 'angular') {
            const attr = kind === 'vue' ? ':data' : '[prop]';
            const doc = `<div ${attr}="foo"/>`;
            const parser = jsonLanguage.parser.configure({strict:true});
            const base = html({nestedAttributes: [{name:attr,parser}]});
            let error;
            try { ({vue,angular}[kind])({base}).language.parser.parse(doc); }
            catch (e) { error = Number(/at (\d+)/.exec(e.message)?.[1]); }
            assert(Number.isInteger(error));
            masked = [units(doc),units(attr),error];
        }
        let strict;
        if (child === jsonLanguage && kind !== 'php-program') {
            const strictJson = new LanguageSupport(jsonLanguage.configure({strict: true}));
            const strictExt = kind === 'php' ? php({baseLanguage: strictJson.language}) : {jinja, liquid}[kind]({base: strictJson});
            // Keep PHP's consumption of one unit after ?> outside the JSON token.
            const gap = kind === 'php' ? '<?= $x ?> ' : '{{x}}';
            const valid = `${gap}{"a": [1,${gap}2]}`;
            const original = EditorState.create({doc:valid, extensions:strictExt});
            const pos = valid.lastIndexOf('2');
            let error;
            try { const bad = original.update({changes:{from:pos,to:pos+1,insert:'!'}}).state; ensureSyntaxTree(bad,bad.doc.length,5000); }
            catch (e) { error = Number(/at (\d+)/.exec(e.message)?.[1]); }
            assert(Number.isInteger(error));
            strict = [units(valid),pos,error];
        }
        const marks = Array(doc.length).fill('-');
        highlightTree(tree, {style: ts => ts.includes(tags.tagName) ? 'T' : ts.includes(tags.string) ? 'S' : ts.includes(tags.attributeValue) ? 'A' : null}, (from,to,style) => marks.fill(style,from,to));
        const lines = [];
        for (let i = 1; i <= state.doc.lines; i++) {
            const line = state.doc.line(i), fold = foldable(state, line.from, line.to);
            lines.push([line.from,line.to,fold ? bounds(fold) : null,getIndentation(state,line.from)]);
        }
        console.log(JSON.stringify({kind, doc:units(doc), mounts, active, regions:child.findRegions(state).map(bounds), completion, changes, marks: marks.join(''), lines, strict, masked}));
    }
} finally {rmSync(scratch, {recursive:true, force:true});}
