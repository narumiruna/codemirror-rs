// node html_base_attachment.mjs <archive-root> > html_base_attachment.jsonl
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';
import {projectedOffsets} from './editor_line_offsets.mjs';

const scratch = mkdtempSync(join(tmpdir(), 'html-base-attachment-'));
try {
    const {pins, load} = pinnedModules(resolve(process.argv[2]), scratch);
    const names = ['html', 'angular', 'vue', 'jinja', 'liquid', 'json'];
    const packages = await Promise.all(names.map(name => load(`@codemirror/lang-${name}`)));
    const {html, autoCloseTags} = packages[0];
    const {jsonLanguage} = packages.at(-1);
    const {EditorState, Compartment} = await load('@codemirror/state');
    const {EditorView} = await load('@codemirror/view');
    const {syntaxTree} = await load('@codemirror/language');
    const custom = label => new Proxy(jsonLanguage.parser, {get(target, key) {
        if (key === 'startParse') return (input, fragments, ranges) => {
            const from = ranges[0].from, to = ranges.at(-1).to;
            calls.push([label, byteAt(from), byteAt(to)]);
            return target.startParse(input, fragments, ranges);
        };
        return Reflect.get(target, key, target);
    }});
    const base = enabled => html({autoCloseTags: enabled, selfClosingTags: false,
        nestedLanguages: [{tag: 'script', attrs: a => a.mode === 'json', parser: custom('script')},
            {tag: 'x-data', parser: custom('body')}],
        nestedAttributes: [{name: 'data-json', tagName: 'x-data', parser: custom('scoped')},
            {name: 'data-json', parser: custom('global')}]});
    let calls, byteAt;
    console.log(JSON.stringify({packages: names.map(name => {
        const {version, integrity, commit} = pins.get(`@codemirror/lang-${name}`);
        return {name, version, integrity, commit};
    })}));
    for (const [i, mode] of names.slice(0, -1).entries()) {
        const make = enabled => i === 0 ? base(enabled) : packages[i][mode]({base: base(enabled)});
        const slot = new Compartment();
        const enabled = make(true);
        const prefix = i >= 3 ? '舟 {{ title }}' : '舟';
        const doc = prefix + '\r\n<x-data data-json=\'"😀"\'>\r\n{"é": 1}\r\n</x-data>\r\n<div data-json="2"></div>\r\n<script mode="json">{"s": 2}</script>\r\n<script>let x = 1;</script>';
        const moves = [
            [doc.indexOf('"é": 1') + '"é": '.length, 1, '30'],
            [null, 4, 'text'],
        ];
        const observe = state => {
            syntaxTree(state);
            const current = calls.slice().sort((a, b) => a[1] - b[1]);
            return {routes: current, close: state.facet(EditorView.inputHandler).includes(autoCloseTags.value)};
        };
        let raw = doc;
        calls = [];
        ({byteAt} = projectedOffsets(raw));
        let state = EditorState.create({doc: raw, extensions: slot.of(enabled)});
        const before = observe(state);
        const steps = [];
        for (let [from, len, insert] of moves) {
            from ??= raw.indexOf('mode="json"') + 'mode="'.length;
            const beforeEdit = raw.slice(0, from), replaced = raw.slice(from, from + len);
            const normalized = str => str.replace(/\r\n|\r/g, '\n').length;
            const start = normalized(beforeEdit), end = start + normalized(replaced);
            const bytes = Buffer.byteLength(beforeEdit);
            raw = beforeEdit + insert + raw.slice(from + len);
            calls = [];
            ({byteAt} = projectedOffsets(raw));
            state = state.update({changes: {from: start, to: end, insert}}).state;
            steps.push({edit: [bytes, bytes + Buffer.byteLength(replaced), insert], ...observe(state)});
        }
        const entry = EditorState.create({doc: '<span', selection: {anchor: 5}, extensions: slot.of(enabled)});
        const type = state => {
            const view = {state, composing: false, dispatch(trs) { this.state = trs.at(-1).state; }};
            const proposal = () => state.update({changes: {from: 5, insert: '>'}, selection: {anchor: 6}});
            if (!state.facet(EditorView.inputHandler).some(handler => handler(view, 5, 5, '>', proposal)))
                view.state = proposal().state;
            return view.state.doc.toString();
        };
        const input = [type(entry), type(entry.update({effects: slot.reconfigure(make(false))}).state)];
        console.log(JSON.stringify({mode, doc, before, steps, input}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
