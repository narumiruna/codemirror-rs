// Replay the pinned parent selection command on standalone language state.
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {dirname, join} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';
import {projectedOffsets} from './editor_line_offsets.mjs';

const root = mkdtempSync(join(tmpdir(), 'setup-attached-parent.'));
try {
    const {install, load} = pinnedModules(process.argv[2], root);
    const {EditorState, EditorSelection} = await load('@codemirror/state');
    const {StreamLanguage} = await load('@codemirror/language');
    const {selectParentSyntax} = await load('@codemirror/commands');
    const configured = {
        JavaScript: ['javascript', 'javascript'],
        TypeScript: ['javascript', 'javascript', {typescript: true}],
        JSX: ['javascript', 'javascript', {jsx: true}],
        TSX: ['javascript', 'javascript', {jsx: true, typescript: true}],
        Python: ['python', 'python'], SQL: ['sql', 'sql'], HTML: ['html', 'html'],
        CSS: ['css', 'css'], LESS: ['less', 'less'], SCSS: ['sass', 'sass'], Sass: ['sass', 'sass', {indented: true}],
        'Angular Template': ['angular', 'angular'], Vue: ['vue', 'vue'],
        PHP: ['php', 'php'], Jinja: ['jinja', 'jinja'], Liquid: ['liquid', 'liquid'],
    };
    const legacy = await import(join(dirname(install('@codemirror/legacy-modes').path), 'mode', 'shell.js'));
    const shell = StreamLanguage.define(legacy.shell);
    const cases = [
        ['JavaScript expression', 'JavaScript', 'const x = call(value + 1¦2);'],
        ['TypeScript type argument', 'TypeScript', 'const xs: Array<num¦ber> = [1];'],
        ['JSX Unicode attribute', 'JSX', 'const node = <Pane title="💡¦字" />;'],
        ['TSX property access', 'TSX', 'const f = (p: Props) => <Pane name={p.na¦me} />;'],
        ['Python nested call', 'Python', 'def pair(x):\r\n    return fn({"x": "猫¦字"})\r\n'],
        ['SQL qualified identifier', 'SQL', 'SELECT app.it¦ems FROM app.items;'],
        ['HTML mounted script', 'HTML', '<article>\r\n<script>const x = call(it¦em);</script>\r\n</article>'],
        ['HTML inline style', 'HTML', '<div style="color: r¦ed;">hi</div>'],
        ['HTML event attribute', 'HTML', '<div onclick="run(ev¦ent)"></div>'],
        ['CSS nested function', 'CSS', 'p { color: rgb(1¦2, 4, 5); }'],
        ['Less variable', 'LESS', '@width: 4px;\r\na { width: @wi¦dth; }'],
        ['SCSS variable', 'SCSS', '$width: 4px;\na { width: $wi¦dth; }'],
        ['Indented Sass value', 'Sass', 'a\r\n  width: 1¦2px\r\nb\r\n  width: 3px'],
        ['Angular binding', 'Angular Template', '<div [title]="user.na¦me">Text</div>'],
        ['Angular nested interpolation', 'Angular Template', '<div>before {{ call(1¦2) }} after</div>'],
        ['Vue directive', 'Vue', '<p :title="user.na¦me">Text</p>'],
        ['Vue nested interpolation', 'Vue', '<p>before {{ call(1¦2) }} after</p>'],
        ['PHP expression', 'PHP', '<?php echo call(1¦2); ?>'],
        ['Jinja HTML overlay', 'Jinja', '<p class="pa¦nel">{% if ready %}<b>{{ name }}</b>{% endif %}</p>'],
        ['Liquid property', 'Liquid', '<p>{{ product.ti¦tle | upcase }}</p>'],
        ['Shell token', 'Shell', 'echo "he¦llo"'],
        ['Multiple script carets', 'JavaScript', 'const a = "💡¦猫", b = cal¦l(42);', 1],
        ['Reversed script range', 'JavaScript', 'const x = call(¦12¦ + 3);', 0, true],
    ];
    for (const [name, language, marked, main = 0, reverse = false] of cases) {
        const loadSupport = async ([pkg, factory, config]) => (await load(`@codemirror/lang-${pkg}`))[factory](config);
        const support = language === 'Shell' ? shell : await loadSupport(configured[language]);
        let source = '';
        const positions = [];
        for (const char of marked) {
            if (char === '¦') positions.push(projectedOffsets(source).units);
            else source += char;
        }
        const {byteAt} = projectedOffsets(source);
        const ranges = reverse ? [EditorSelection.range(positions[1], positions[0])] : positions.map(at => EditorSelection.cursor(at));
        let state = EditorState.create({doc: source, selection: EditorSelection.create(ranges, main),
            extensions: [support, EditorState.allowMultipleSelections.of(true)]});
        const snapshot = () => ({main: state.selection.mainIndex,
            ranges: state.selection.ranges.map(r => [byteAt(r.anchor), byteAt(r.head), r.undirectional])});
        const start = snapshot(), steps = [];
        for (let step = 0; step < 15; step++) {
            const done = selectParentSyntax({state, dispatch: tr => { state = tr.state; }});
            steps.push({done, ...snapshot()});
            if (!done) break;
        }
        console.log(JSON.stringify({name, language, source, start, steps}));
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
