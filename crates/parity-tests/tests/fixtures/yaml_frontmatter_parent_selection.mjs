// Replay the pinned parent syntax command across the YAML front matter wrapper.
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {dirname, join} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';
import {projectedOffsets} from './editor_line_offsets.mjs';

const root = mkdtempSync(join(tmpdir(), 'yaml-parent-selection.'));
try {
    const {install, load} = pinnedModules(process.argv[2], root);
    const {EditorState, EditorSelection} = await load('@codemirror/state');
    const {LanguageSupport, StreamLanguage} = await load('@codemirror/language');
    const {selectParentSyntax} = await load('@codemirror/commands');
    const {yaml, yamlFrontmatter} = await load('@codemirror/lang-yaml');
    const {json} = await load('@codemirror/lang-json');
    const {wast} = await load('@codemirror/lang-wast');
    const {rust} = await load('@codemirror/lang-rust');
    const {html} = await load('@codemirror/lang-html');
    const {javascript} = await load('@codemirror/lang-javascript');
    const {lezer} = await load('@codemirror/lang-lezer');
    const {javaLanguage} = await load('@codemirror/lang-java');
    const {shell} = await import(join(dirname(install('@codemirror/legacy-modes').path), 'mode', 'shell.js'));
    const support = {yaml: yaml(), json: json(), wast: wast(), rust: rust(), lezer: lezer(),
        shell: StreamLanguage.define(shell),
        html: html(), tsx: javascript({jsx: true, typescript: true}),
        members: new LanguageSupport(javaLanguage.configure({top: 'ClassContent', strict: true}))};
    const header = '---\r\nmeta: {name: "猫💡", flags: [true, false]}\r\n---\r\n';
    const cases = [
        ['YAML header flow value', 'json', '---\r\nmeta: {name: "猫¦💡", flags: [true, false]}\r\n---\r\n{"out": true}'],
        ['opening delimiter', 'json', '-¦--\r\nmeta: 1\r\n---\r\n{}'],
        ['closing delimiter', 'json', '---\r\nmeta: 1\r\n--¦-\r\n{}'],
        ['JSON Unicode string in body', 'json', `${header}{"items": ["💡¦字", 12]}\r\n`],
        ['JSON at the body start', 'json', `${header}¦{"items": [true]}`],
        ['YAML body after YAML header', 'yaml', `${header}out: {items: [1, 4¦2]}\r\n`],
        ['WAST child application', 'wast', `${header}(module (func (i32.co¦nst 42)))`],
        ['Rust body block', 'rust', `${header}fn f() { let x = "猫¦字"; }\r\n`],
        ['Lezer rule in body', 'lezer', `${header}@top Document { va¦lue+ }\r\nvalue { "x" }`],
        ['Strict Java ClassContent body', 'members', `${header}int x = 4¦2;\r\nvoid f() {}`],
        ['JavaScript nested in HTML body', 'html', `${header}<article><script>const x = call(1¦2);</script></article>`],
        ['Shell token in body', 'shell', `${header}echo "猫¦字"\r\nls -l\r\n`],
        ['TSX without header', 'tsx', 'const node = <Pane name="猫¦字" />;'],
        ['JSON whole body without header', 'json', '¦{"x": 12}¦', 0, true],
        ['Multiple carets in header and body', 'json', '---\nflag: tr¦ue\n---\n{"x": 1¦2}', 1],
        ['Unclosed front matter', 'json', '---\nitems: [t¦rue, false]\n'],
        ['Selection spanning header and body', 'json', '---\nflag: ¦true\n---\n{"x":¦ 12}'],
    ];
    for (const [name, language, marked, main = 0, reverse = false] of cases) {
        let source = '';
        const positions = [];
        for (const char of marked) {
            if (char === '¦') positions.push(projectedOffsets(source).units);
            else source += char;
        }
        const {byteAt} = projectedOffsets(source);
        const spanning = name === 'Selection spanning header and body';
        const ranges = reverse ? [EditorSelection.range(positions[1], positions[0])]
            : spanning ? [EditorSelection.range(positions[0], positions[1])]
            : positions.map(at => EditorSelection.cursor(at));
        let state = EditorState.create({doc: source, selection: EditorSelection.create(ranges, main),
            extensions: [yamlFrontmatter({content: support[language]}), EditorState.allowMultipleSelections.of(true)]});
        const snapshot = () => ({main: state.selection.mainIndex,
            ranges: state.selection.ranges.map(r => [byteAt(r.anchor), byteAt(r.head), r.undirectional])});
        const start = snapshot(), steps = [];
        for (let step = 0; step < 12; step++) {
            const done = selectParentSyntax({state, dispatch: tr => { state = tr.state; }});
            steps.push({done, ...snapshot()});
            if (!done) break;
        }
        console.log(JSON.stringify({name, language, source, start, steps}));
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
