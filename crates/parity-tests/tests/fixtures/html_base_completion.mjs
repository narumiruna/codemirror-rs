// node html_base_completion.mjs <archive-root> > html_base_completion.jsonl
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

const root = mkdtempSync(join(tmpdir(), 'html-base-schema-'));
try {
    const {pins, load} = pinnedModules(resolve(process.argv[2]), root);
    const {Compartment, EditorState} = await load('@codemirror/state');
    const {CompletionContext} = await load('@codemirror/autocomplete');
    const {html} = await load('@codemirror/lang-html');
    const bundles = {};
    const names = ['html', 'angular', 'vue', 'jinja', 'liquid'];
    for (const name of names) bundles[name] = (await load(`@codemirror/lang-${name}`))[name];
    console.log(JSON.stringify({packages: names.map(name => {
        const {version, integrity, commit} = pins.get(`@codemirror/lang-${name}`);
        return {name, version, integrity, commit};
    })}));
    const rotate = alt => html({extraTags: {
        'x-box': {attrs: {role: ['local'], '2': null, '1': null, token: [alt ? 'third' : 'first', 'second']},
            children: alt ? ['x-alt'] : ['x-inner', 'span'], globalAttrs: false},
        'x-inner': {attrs: {}},
    }, extraGlobalAttributes: {role: ['global'], 'x-global': ['on', 'off']}});
    for (const mode of names) {
        const prefix = ['jinja', 'liquid'].includes(mode) ? '舟 {{ title }}\r\n' : '舟 😀\r\n';
        const make = alt => mode === 'html' ? rotate(alt) : bundles[mode]({base: rotate(alt)});
        for (const [name, input] of [
            ['children', '<x-box><x-|'],
            ['local names', '<x-box to|'],
            ['local values', '<x-box token=\'f|\'>'],
            ['recovered quoted local values', '<x-box token==\t\'f|\'>'],
            ['recovered unquoted local values', '<x-box token==f|>'],
            ['global value on local-only name list', '<x-box role="g|">'],
            ['global attributes', '<x-inner x-g|'],
            ['outside custom subtree', '<x-inner></x-inner> <x-|'],
        ]) {
            const cut = input.indexOf('|');
            const doc = prefix + input.replace('|', '');
            const offsets = projectedOffsets(doc);
            const pos = prefix.replaceAll('\r\n', '\n').length + cut;
            const slot = new Compartment();
            const original = EditorState.create({doc, extensions: slot.of(make(false))});
            const updated = original.update({effects: slot.reconfigure(make(true))}).state;
            function query(state) {
                return state.languageDataAt('autocomplete', pos).map(source => {
                    const result = source(new CompletionContext(state, pos, false));
                    if (!result) return null;
                    const options = result.options
                        .map(option => [option.label, option.type ?? null, option.apply ?? null])
                        .filter(([label]) => !['global attributes', 'outside custom subtree'].includes(name) || label.startsWith('x-'));
                    return {from: offsets.byteAt(result.from), to: offsets.byteAt(result.to ?? pos), options};
                });
            }
            console.log(JSON.stringify({mode, name, doc, at: offsets.byteAt(pos), before: query(original), after: query(updated)}));
        }
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
