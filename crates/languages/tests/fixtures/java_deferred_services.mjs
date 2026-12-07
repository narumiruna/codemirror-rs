// node java_deferred_services.mjs <verified archive root>
import assert from 'node:assert/strict';
import { mkdtempSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { resolve, join } from 'node:path';
import { pinnedModules } from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';
const dir = mkdtempSync(join(tmpdir(), 'java-deferred-'));
try {
    const { load } = pinnedModules(resolve(process.argv[2]), dir, { offline: true });
    const { EditorState } = await load('@codemirror/state');
    const { LanguageDescription, LanguageSupport, forceParsing, foldable, getIndentation } =
        await load('@codemirror/language');
    const { javaLanguage } = await load('@codemirror/lang-java');
    const { markdown } = await load('@codemirror/lang-markdown');
    const language = javaLanguage.configure({ top: 'ClassContent' });
    let done,
        calls = 0;
    const deferred = LanguageDescription.of({
        name: 'Java',
        load() {
            calls++;
            return new Promise((r) => (done = () => r(new LanguageSupport(language))));
        },
    });
    const md = markdown({ codeLanguages: () => deferred });
    const doc = 'intro\n> ```java\n> void f() {\n>   /*😀*/ g();\n> }\n> ```';
    const view = {
        state: EditorState.create({
            doc,
            extensions: [md, md.language.data.of({ role: 'M' }), language.data.of({ role: 'J' })],
        }),
        dispatch(tr) {
            this.state = this.state.update(tr).state;
        },
    };
    const publish = () => assert(forceParsing(view, view.state.doc.length, Infinity));
    function sample(s) {
        const regions = language.findRegions(s).map((r) => [r.from, r.to]);
        const data = Array.from({ length: s.doc.length + 1 }, (_, i) =>
            [-1, 1].map((side) => s.languageDataAt('role', i, side).join('')).join(''),
        ).join('');
        const folds = [],
            indent = [];
        for (let i = 1; i <= s.doc.lines; i++) {
            const line = s.doc.line(i);
            const fold = foldable(s, line.from, line.to);
            folds.push(fold ? [fold.from, fold.to] : null);
            indent.push(getIndentation(s, line.from));
        }
        return { regions, data, folds, indent };
    }
    publish();
    const old = view.state,
        before = sample(old);
    view.dispatch({ changes: { from: 0, to: 5, insert: 'heading' } });
    publish();
    const pending = sample(view.state);
    done();
    await deferred.load();
    publish();
    const loaded = sample(view.state);
    assert.deepEqual(sample(old), before);
    assert.equal(calls, 1);
    console.log(JSON.stringify({ doc, before, pending, loaded }));
} finally {
    rmSync(dir, { recursive: true, force: true });
}
