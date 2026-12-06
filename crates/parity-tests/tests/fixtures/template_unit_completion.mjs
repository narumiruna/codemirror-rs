// node template_unit_completion.mjs <offline-archive-root>
import assert from 'node:assert/strict';
import {appendFileSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local npm archives');
const scratch = mkdtempSync(join(tmpdir(), 'template-unit-completion-'));
const dateNow = Date.now;
const units = text => text.split('').map(unit => unit.charCodeAt(0));
const words = ['', 'x_09', 'å😀\ud800', 'abc.abc', '\u00b7', '\u00c0', '\n', 'a\r', '\uFEFF'];
try {
    const {load, install} = pinnedModules(resolve(process.argv[2]), scratch, {offline: true});
    appendFileSync(install('@codemirror/autocomplete').url, '\nexport {checkValid};\n');
    const {EditorState, Text} = await load('@codemirror/state');
    const {forceParsing, syntaxTree} = await load('@codemirror/language');
    const {CompletionContext, checkValid} = await load('@codemirror/autocomplete');
    const {jinja, jinjaCompletionSource} = await load('@codemirror/lang-jinja');
    const {liquid, liquidCompletionSource} = await load('@codemirror/lang-liquid');
    Date.now = () => 4_000_000; // Compare completed syntax, not deadlines.
    for (const [grammar, bundle, configured] of [
        ['jinja', jinja(), jinjaCompletionSource], ['liquid', liquid(), liquidCompletionSource],
    ]) {
        const cases = [
            ['tags', ['{% fr•agment %}'], false],
            ['before tag name', ['{% •fragment %}'], true],
            ['filters', ['{{ value | cap•italize }}'], false],
            ['before filter name', ['{{ value | •capitalize }}'], true],
            ['expression at a supplementary position', ['<b>😀</b>{{ caf•é }}'], false],
            ['expression with unpaired surrogate', ['{{ ca\ud800•se }}'], true],
            ['interpolation and stored line boundaries', ['{{ value |', '  cap•italize }}'], true],
            ['member', ['{{ user.profile.n•ame }}'], true],
            ['member after dot', ['{{ user.profile.•name }}'], false],
            ['member after quoted subscript', ['{{ user["clé\udc00"].n•ame }}'], false],
            ['member after dynamic subscript', ['{{ user[k].n•ame }}'], true],
            ['loop property', ['{{ forloop.f•irst }}'], true],
            ['table loop property', ['{{ tablerowloop.c•ol }}'], false],
            ['loop property with more than one segment', ['{{ forloop.x.f•irst }}'], true],
            ['string suppresses or falls back according to dialect', ['{{ "\ud800x•yz" }}'], true],
            ['number suppresses or falls back according to dialect', ['{{ 1•23 }}'], false],
            ['CSS attribute near an excluded range', ['<div style="color: r•{{ word }}ed">x</div>'], true],
            ['HTML markup', ['{{ word }}<di•v>'], true],
            ['JS locals', ['{{ word }}<script>const example = 1; ex•ample;</script>'], true],
            ['JS definition suppresses fixed completions', ['<script>const a• = 1; a.x;</script>{{ word }}'], true],
            ['JS definition suppresses implicit fixed completions', ['<script>const a• = 1; a.x;</script>{{ word }}'], false],
            ['JS dot suppresses fixed completions', ['<script>const a = 1; a.•x;</script>{{ word }}'], true],
            ['JS property suppresses fixed completions across a template gap', ['<script>const a = {{ value }}; a.x•;</script>'], true],
        ];
        if (grammar === 'jinja') cases.push(['comment', ['{# comme•nt #}'], true]);
        else cases.push(['inline comment', ['{% # comme•nt %}'], true], ['comment', ['{% comment %}co•mment{% endcomment %}'], false]);
        for (const [name, marked, explicit] of cases) {
            let cursor, offset = 0;
            const lines = marked.map(line => {
                const marker = line.indexOf('•');
                if (marker >= 0) cursor = offset + marker;
                const text = line.replace('•', '');
                offset += text.length + 1;
                return text;
            });
            assert(cursor !== undefined);
            const view = {state: EditorState.create({doc: Text.of(lines),
                extensions: [bundle, EditorState.lineSeparator.of('::')]}),
            dispatch(spec) { this.state = this.state.update(spec).state; }};
            assert(forceParsing(view, view.state.doc.length, 1000));
            const {state} = view;
            const context = () => new CompletionContext(state, cursor, explicit);
            const capture = result => result ? {from: result.from, to: result.to ?? null, filter: result.filter ?? true,
                options: result.options.map(item => [units(item.label), item.type ?? null]),
                valid: result.validFor instanceof RegExp ? words.map(word =>
                    checkValid(result.validFor, EditorState.create({doc: Text.of([word])}), 0, word.length)) : null} : null;
            const paths = [];
            const source = configured({tags: [{label: 'first\udfff', type: 'keyword'}],
                filters: [{label: 'custom\ud800', type: 'function'}], variables: [{label: 'extra\ud801', type: 'keyword'}],
                properties(path, gotState, gotContext) {
                    assert.equal(gotState, state);
                    assert.equal(gotContext.pos, cursor);
                    assert.equal(gotContext.explicit, explicit);
                    paths.push(path.map(units));
                    return [{label: path.join('♦') + '⇒\ud800', type: 'property'}];
                }});
            const direct = capture(source(context()));
            const sources = state.languageDataAt('autocomplete', cursor, -1).map(fn => capture(fn(context())));
            const brackets = state.languageDataAt('closeBrackets', cursor, -1)[0]?.brackets ?? null;
            console.log(JSON.stringify({name, grammar, lines: lines.map(units), cursor, explicit, paths, direct, sources,
                brackets, node: syntaxTree(state).resolveInner(cursor, -1).name, words: words.map(units)}));
        }
    }
} finally {
    Date.now = dateNow;
    rmSync(scratch, {recursive: true, force: true});
}
