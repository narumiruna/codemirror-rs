// node template_configured_completion.mjs <archive-root> > template_configured_completion.jsonl
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

const root = mkdtempSync(join(tmpdir(), 'template-configured-completion-'));
try {
    const {pins, load} = pinnedModules(resolve(process.argv[2]), root);
    const {Compartment, EditorState, Facet} = await load('@codemirror/state');
    const {CompletionContext} = await load('@codemirror/autocomplete');
    const {html} = await load('@codemirror/lang-html');
    const {jinja} = await load('@codemirror/lang-jinja');
    const {liquid} = await load('@codemirror/lang-liquid');
    const phase = Facet.define({combine: values => values[0]});
    const names = ['@codemirror/lang-jinja', '@codemirror/lang-liquid'];
    console.log(JSON.stringify({packages: names.map(key => {
        const {name, version, integrity, commit} = pins.get(key);
        return {name, version, integrity, commit};
    })}));
    for (const [mode, make] of [['jinja', jinja], ['liquid', liquid]]) {
        const body = [
            ['reserved keyword', '{% i|f true %}', false],
            ['custom tag', '{% custom| %}', false],
            ['explicit empty tag', '{% | %}', true],
            ['variable', '{{ acco|unt }}', false],
            ['filter', '{{ account | tr^im }}', false, '^'],
            ['member', '{{ account.profile.ci|ty }}', false],
            ['empty member', '{{ account.profile.| }}', true],
            ['unresolved path', '{{ unknown.profile.foo| }}', false],
            ['html inheritance', '<aside><x-|', false],
        ];
        if (mode === 'liquid') body.push(
            ['quoted subscript', '{{ account["café"].city| }}', false],
            ['dynamic subscript', '{{ account[index].city| }}', false],
            ['builtin property', '{{ forloop.in|dex }}', false],
            ['builtin path does not invoke callback', '{{ forloop.index.any| }}', false],
        );
        for (const [name, template, explicit, marker = '|'] of body) {
            const prefix = '舟😀\r\n';
            const doc = prefix + template.replace(marker, '');
            const {byteAt} = projectedOffsets(doc);
            const at = prefix.replace('\r\n', '\n').length + template.indexOf(marker);
            const propertyPaths = [];
            const style = v => [phase.of(v), make({base: html({extraTags: {'aside': {children: ['x-hint']}}}),
                tags: [{label: 'if', detail: `custom ${v}`}, {label: `xTag-${v}`}],
                variables: [{label: `account-${v}`, type: 'variable'}],
                ...(mode === 'liquid' ? {filters: [{label: `trim-${v}`, type: 'function'}]} : {}),
                properties(path, state, context) {
                    propertyPaths.push([path, state.facet(phase), byteAt(context.pos), context.explicit]);
                    return path[0] === 'account' ? [{label: `${state.facet(phase)}:${path.slice(1).join('.')}`, type: 'property'}] : [];
                }})];
            const slot = new Compartment();
            const initial = EditorState.create({doc, extensions: slot.of(style('initial'))});
            const after = initial.update({effects: slot.reconfigure(style('current'))}).state;
            function inspect(state) {
                propertyPaths.length = 0;
                const results = state.languageDataAt('autocomplete', at).map(source => {
                    const result = source(new CompletionContext(state, at, explicit));
                    return result ? {from: byteAt(result.from), to: result.to == null ? null : byteAt(result.to),
                        items: result.options.map(o => [o.label, o.type ?? null, o.detail ?? null])} : null;
                });
                return {results, calls: propertyPaths.slice()};
            }
            console.log(JSON.stringify({mode, name, doc, at: byteAt(at), explicit, current: inspect(after), retained: inspect(initial)}));
        }
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
