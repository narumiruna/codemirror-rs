// Replay selection expansion through mounted LR trees in original UTF-8 bytes.
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {dirname, join} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';
import {projectedOffsets} from './editor_line_offsets.mjs';

const scratch = mkdtempSync(join(tmpdir(), 'cm-markdown-lr-parent.'));
try {
    const {install, load} = pinnedModules(process.argv[2], scratch);
    const {EditorState, EditorSelection} = await load('@codemirror/state');
    const {selectParentSyntax} = await load('@codemirror/commands');
    const {LanguageDescription, LanguageSupport, StreamLanguage} = await load('@codemirror/language');
    const {markdown} = await load('@codemirror/lang-markdown');
    const names = ['cpp', 'go', 'java', 'lezer', 'rust', 'xml', 'yaml'];
    const codeLanguages = await Promise.all(names.map(async name => {
        const module = await load(`@codemirror/lang-${name}`);
        return LanguageDescription.of({name, support: module[name]()});
    }));
    const {sass} = await load('@codemirror/lang-sass');
    codeLanguages.push(
        LanguageDescription.of({name: 'css', support: (await load('@codemirror/lang-css')).css()}),
        LanguageDescription.of({name: 'less', support: (await load('@codemirror/lang-less')).less()}),
        LanguageDescription.of({name: 'scss', support: sass()}),
        LanguageDescription.of({name: 'sass', support: sass({indented: true})}),
    );
    const {javascript} = await load('@codemirror/lang-javascript');
    const {html} = await load('@codemirror/lang-html');
    const {python} = await load('@codemirror/lang-python');
    const {sql} = await load('@codemirror/lang-sql');
    codeLanguages.push(
        LanguageDescription.of({name: 'js', support: javascript()}),
        LanguageDescription.of({name: 'ts', support: javascript({typescript: true})}),
        LanguageDescription.of({name: 'jsx', support: javascript({jsx: true})}),
        LanguageDescription.of({name: 'tsx', support: javascript({typescript: true, jsx: true})}),
        LanguageDescription.of({name: 'python', support: python()}),
        LanguageDescription.of({name: 'sql', support: sql()}),
        LanguageDescription.of({name: 'html', support: html()}),
    );
    for (const name of ['php', 'jinja', 'liquid', 'angular', 'vue']) {
        const api = await load(`@codemirror/lang-${name}`);
        codeLanguages.push(LanguageDescription.of({name, support: api[name]()}));
    }
    const legacy = dirname(install('@codemirror/legacy-modes').path);
    for (const name of ['shell', 'diff']) {
        const mode = (await import(join(legacy, 'mode', `${name}.js`)))[name];
        codeLanguages.push(LanguageDescription.of({name, support: new LanguageSupport(StreamLanguage.define(mode))}));
    }
    const {javaLanguage} = await load('@codemirror/lang-java');
    const javaMembers = javaLanguage.configure({top: 'ClassContent', strict: true});
    codeLanguages.push(LanguageDescription.of({name: 'java-members', support: new LanguageSupport(javaMembers)}));
    const host = markdown({codeLanguages});
    const cases = [
        ['C++ expression', '猫\n\n```cpp\nint main() { return 1¦2 + 3; }\n```\n'],
        ['Go call in CRLF quote', '> ```go\r\n> package example\r\n> func f() {\r\n>   print("💡¦字")\r\n> }\r\n> ```\r\n'],
        ['Java list fence', '- ```java\n  class Test {\n      int x = 4¦2;\n  }\n  ```\n- next'],
        ['configured Java members', '> ```java-members\r\n> int x = 4¦2;\r\n> void f() {}\r\n> ```'],
        ['Lezer rule', '```lezer\n@top Document { val¦ue+ }\nvalue { "x" }\n```'],
        ['Rust block in CRLF quote', '> ```rust\r\n> fn f() {\r\n>     let x = "💡¦字";\r\n> }\r\n> ```'],
        ['XML tag in CRLF quote', '> ```xml\r\n> <root>\r\n>   <item label="💡¦字"/>\r\n> </root>\r\n> ```'],
        ['YAML flow block', '```yaml\nx: { a: [1, 4¦2], b: no }\n```'],
        ['CSS function in CRLF quote', '> ```css\r\n> .top {\r\n>   color: rgb(1¦2, 3, 4);\r\n> }\r\n> ```'],
        ['Less variable in list fence', '- ```less\n  @width: 4px;\n  a { width: @wi¦dth; }\n  ```'],
        ['SCSS selector in a quote', '> ```scss\n> $width: 4px;\n> a { width: $wi¦dth; }\n> ```'],
        ['indented Sass block in CRLF quote', '> ```sass\r\n> a\r\n>   width: 1¦2px\r\n> b\r\n>   width: 3px\r\n> ```'],
        ['JavaScript nested expression', '猫\n\n```js\nconst task = () => fn({x: 1¦2});\n```'],
        ['TypeScript list fence', '- ```ts\n  const x: Array<num¦ber> = [1];\n  ```'],
        ['JSX in a CRLF quote', '> ```jsx\r\n> const x = <Pane>\r\n>   <Item text="💡¦猫" />\r\n> </Pane>;\r\n> ```'],
        ['TSX attribute expression', '```tsx\ninterface Props { name: string }\nconst f = (p: Props) => <Pane name={p.na¦me} />;\n```'],
        ['Python nested call in a quote', '> ```python\r\n> def f():\r\n>     return fn({"x": "猫¦字"})\r\n> ```'],
        ['SQL parenthesized expression', '```sql\nSELECT (1¦2 + 3) AS result FROM example;\n```'],
        ['HTML ordinary quoted attribute', '```html\n<div class="pa¦nel"><p>text</p></div>\n```'],
        ['HTML embedded JavaScript in a quoted fence', '> ```html\r\n> <script>\r\n>   const x = call(1¦2);\r\n> </script>\r\n> ```'],
        ['HTML embedded CSS in a quoted fence', '> ```html\r\n> <style>\r\n>   .item { width: 1¦2px }\r\n> </style>\r\n> ```'],
        ['HTML JavaScript event attribute', '```html\n<button onclick="save(1¦2)">Save</button>\n```'],
        ['HTML inline CSS value', '```html\n<p style="width: 1¦2px; color: red">Text</p>\n```'],
        ['HTML TypeScript body', '```html\n<script lang="ts">const x: boo¦lean = true</script>\n```'],
        ['HTML JSON script body', '```html\n<script type="application/json">{"items":[1¦2,3]}</script>\n```'],
        ['Markdown HTML block', '<section>\n  <p class="pa¦nel">Text</p>\n</section>\n\nPlain.'],
        ['PHP expression in a CRLF quote', '> ```php\r\n> <section>\r\n> <?php echo call(1¦2); ?>\r\n> </section>\r\n> ```'],
        ['PHP HTML overlay with a content gap', '```php\n<section><b class="pa¦nel"><?php echo $name; ?></b></section>\n```'],
        ['Jinja filter expression', '```jinja\n<section>{% if enabled %}<b>{{ user.na¦me | upper }}</b>{% endif %}</section>\n```'],
        ['Jinja HTML overlay across template code', '```jinja\n<section class="pa¦nel">{% if ready %}<b>{{ name }}</b>{% endif %}</section>\n```'],
        ['Liquid property in a quote', '> ```liquid\r\n> <section>\r\n> {{ product.ti¦tle | upcase }}\r\n> </section>\r\n> ```'],
        ['Liquid HTML overlay across template code', '```liquid\n<section class="x¦y">{% if ready %}<b>{{ name }}</b>{% endif %}</section>\n```'],
        ['Angular interpolation in a quote', '> ```angular\r\n> <section>\r\n>   {{ call(1¦2) }}\r\n> </section>\r\n> ```'],
        ['Angular binding in a fence', '```angular\n<div [title]="user.na¦me">Text</div>\n```'],
        ['Vue interpolation in a quote', '> ```vue\r\n> <template>\r\n>   <p>{{ call(1¦2) }}</p>\r\n> </template>\r\n> ```'],
        ['Vue directive plus HTML', '```vue\n<p :title="user.na¦me">Text</p>\n```'],
        ['Shell token in a CRLF quote', '> ```shell\r\n> echo "猫¦字"\r\n> ls -l\r\n> ```'],
        ['Diff line in a list fence', '- ```diff\n  @@ -1 +1 @@\n  -o¦ld\n  +new\n  ```'],
        ['caret outside Rust quote prefix', '> ```rust\n> fn f() {\n¦>     let x = 1;\n> }\n> ```'],
        ['caret at a Go segment end', '> ```go\r\n> package example\r\n> var x = "字"¦\r\n> ```'],
        ['reversed Java statement selection', '```java\nclass T { void f() { call(¦42¦); } }\n```', 0, true],
        ['C++, XML and prose carets', '*no¦te*\n\n```cpp\nint x = 1¦2;\n```\n\n```xml\n<a>no¦tes</a>\n```', 2],
    ];
    for (const [name, marked, main = 0, reverse = false] of cases) {
        let source = '';
        const heads = [];
        for (const char of marked) {
            if (char === '¦') heads.push(source.replace(/\r\n?/g, '\n').length);
            else source += char;
        }
        const offsets = projectedOffsets(source);
        const ranges = reverse ? [EditorSelection.range(heads[1], heads[0])] : heads.map(at => EditorSelection.cursor(at));
        let state = EditorState.create({doc: source, selection: EditorSelection.create(ranges, main),
            extensions: [EditorState.allowMultipleSelections.of(true), host]});
        const snapshot = state => ({main: state.selection.mainIndex,
            ranges: state.selection.ranges.map(r => [offsets.byteAt(r.anchor), offsets.byteAt(r.head), r.undirectional])});
        const start = snapshot(state), steps = [];
        let cold;
        for (let step = 0; step < 15; step++) {
            if (name === 'PHP expression in a CRLF quote' && step === 6) {
                // The warm parser cache reaches the PHP opening marker first.
                let fresh = EditorState.create({doc: source, selection: state.selection, extensions: host});
                const done = selectParentSyntax({state: fresh, dispatch: tr => { fresh = tr.state; }});
                cold = {step, result: {done, ...snapshot(fresh)}};
            }
            const done = selectParentSyntax({state, dispatch: tr => { state = tr.state; }});
            steps.push({done, ...snapshot(state)});
            if (!done) break;
        }
        console.log(JSON.stringify({name, source, start, steps, cold}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
