// node php_unit_state.mjs <offline archive root> > php_unit_state.jsonl
// Captures only PHP syntax and editor queries. It does not run PHP.
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const units = text => text.split('').map(ch => ch.charCodeAt(0));
const span = value => value ? [value.from, value.to] : null;
const emit = row => console.log(JSON.stringify(row));
function strictOffset(error) {
    const match = /^No parse at (\d+)$/.exec(error.message);
    if (!(error instanceof SyntaxError) || !match) throw error;
    return Number(match[1]);
}

assert.equal(process.argv.length, 3, 'provide local npm archives');
const archives = resolve(process.argv[2]);
const scratch = mkdtempSync(join(tmpdir(), 'php-unit-state-'));
try {
    const {pins, installed, load} = pinnedModules(archives, scratch);
    // The loader checks SHA512. Require local archives before it can load anything.
    for (const {name, version} of pins.values()) {
        const file = join(archives, name.replace('/', '__'), `${name.split('/').at(-1)}-${version}.tgz`);
        assert(existsSync(file), `missing offline archive: ${file}`);
    }
    const {php, phpLanguage} = await load('@codemirror/lang-php');
    const {jsonLanguage} = await load('@codemirror/lang-json');
    const {insertBracket} = await load('@codemirror/autocomplete');
    const {CharCategory, Compartment, EditorState, Prec, Text} = await load('@codemirror/state');
    const {IndentContext, defineLanguageFacet, foldable, foldNodeProp, forceParsing, getIndentation,
        indentNodeProp, language, languageDataProp, matchBrackets, syntaxTree} = await load('@codemirror/language');
    const {NodeProp} = await load('@lezer/common');
    const {highlightTree, styleTags, tags} = await load('@lezer/highlight');
    const modes = {
        Program: php({plain: true, baseLanguage: null}).language,
        Template: php({baseLanguage: null}).language,
    };
    const marker = new NodeProp();
    const names = new Map(Object.entries(tags).map(([name, tag]) => [tag, name]));
    for (const [tag, name] of [
        [tags.function(tags.variableName), 'variableName.function'],
        [tags.function(tags.definition(tags.variableName)), 'variableName.definition.function'],
        [tags.definition(tags.className), 'className.definition'],
        [tags.function(tags.propertyName), 'propertyName.function'],
        [tags.special(tags.propertyName), 'propertyName.special'],
        [tags.special(tags.string), 'string.special'],
    ]) names.set(tag, name);

    function complete(state) {
        const view = {state, dispatch(spec) { this.state = this.state.update(spec).state; }};
        assert(forceParsing(view, state.doc.length, 5000));
        return view.state;
    }
    function nodes(tree) {
        const rows = [];
        let depth = 0;
        tree.iterate({
            enter(n) { rows.push([depth++, n.type.id, n.name, n.from, n.to, n.type.prop(marker) ?? null]); },
            leave() { depth--; },
        });
        return rows;
    }
    function metadata(state) {
        const inner = state.doc.toString().indexOf('😀') + 1;
        return {
            regions: phpLanguage.findRegions(state).map(span),
            presence: [0, inner, state.doc.length].map(at => [-1, 1].map(side => phpLanguage.isActiveAt(state, at, side))),
            probe: [-1, 1].map(side => state.languageDataAt('probe', inner, side)),
            comments: state.languageDataAt('commentTokens', inner),
            wordChars: state.languageDataAt('wordChars', inner),
            closeBrackets: state.languageDataAt('closeBrackets', inner),
            categories: ['$', '-', '#'].map(ch => state.charCategorizer(inner)(ch) === CharCategory.Word),
            completion: state.languageDataAt('autocomplete', inner).length,
        };
    }
    function snapshot(state) {
        const tree = syntaxTree(state), source = state.doc.toString();
        assert.equal(tree.length, source.length);
        const folds = [], indents = [], highlights = [], brackets = [];
        for (let n = 1; n <= state.doc.lines; n++) {
            const {from, to} = state.doc.line(n);
            folds.push(span(foldable(state, from, to)));
            indents.push(getIndentation(state, from) ?? null);
        }
        const indentQueries = [];
        for (let i = 0; i < source.length; i++) {
            if (!'({['.includes(source[i])) continue;
            const at = i + 1;
            for (const simulateDoubleBreak of [false, true]) {
                const context = new IndentContext(state, {simulateBreak: at, simulateDoubleBreak,
                    overrideIndentation: from => from === 0 ? 4 : -1});
                indentQueries.push([at, simulateDoubleBreak, getIndentation(context, at) ?? null]);
            }
        }
        highlightTree(tree, {style(list) {
            return list.map(tag => {
                assert(names.has(tag), `unknown PHP tag: ${tag}`);
                return names.get(tag);
            }).join(' ') || null;
        }}, (from, to, style) => {
            const last = highlights.at(-1);
            if (last && last[1] === from && last[2] === style) last[1] = to;
            else highlights.push([from, to, style]);
        });
        for (let i = 0; i < source.length; i++) {
            const dir = '([{<'.includes(source[i]) ? 1 : ')]}>'.includes(source[i]) ? -1 : 0;
            if (!dir && source.slice(i, i+2) !== '#[') continue;
            const direction = dir || 1, at = i + (direction < 0 ? 1 : 0);
            const match = matchBrackets(state, at, direction);
            brackets.push([at, direction, match ? [span(match.start), span(match.end), match.matched] : null]);
        }
        return {nodes: nodes(tree), folds, indents, indentQueries, highlights, brackets, ...metadata(state)};
    }
    function raw(parser, source) {
        try { return {nodes: nodes(parser.parse(source))}; }
        catch (error) { return {offset: strictOffset(error)}; }
    }
    function stateFor(lines, extensions) {
        return complete(EditorState.create({doc: Text.of(lines), extensions}));
    }

    const prefixes = ['case ', 'default:', 'endif', 'endfor', 'endforeach', 'endswitch', 'endwhile',
        'else', 'elseif', '{', '}', '\ufeff\u00a0\t}', '\r\n\u2028\u2029case ', '\u1680\u200a\u202f\u205f\u3000}',
        '', 'case', 'case\t', 'case  ', 'enddeclare', 'ELSE', ' elseifx', ' } ', '}\n', '\u0085}', '\u180e}',
        '\u200b}', '\ud800}', '\udc00}', 'else\0'];
    const stock = phpLanguage.data.combine([])[0];
    const rows = phpLanguage.parser.nodeSet.types.map(t => [t.id, t.name, t.isTop, t.isSkipped,
        t.isAnonymous, t.isError, t.prop(NodeProp.group) ?? null, t.prop(NodeProp.isolate) ?? null,
        t.prop(NodeProp.openedBy) ?? null, t.prop(NodeProp.closedBy) ?? null,
        !!t.prop(indentNodeProp), !!t.prop(foldNodeProp), t.prop(languageDataProp) === phpLanguage.data]);
    emit({kind: 'rows', pins: Array.from(installed.keys()).sort().map(name => {
        const {version, integrity} = pins.get(name);
        return [name, version, integrity];
    }), rows, prefixes: prefixes.map(units), matches: prefixes.map(p => stock.indentOnInput.test(p)),
    comments: stock.commentTokens, wordChars: stock.wordChars, closeBrackets: stock.closeBrackets});

    const program = ['/*😀\rnote', ' keep */', 'namespace A\\B;', '#[Example]', 'class Demo {',
        '\tpublic function test(A\\B&C $x): D\\E {', '    label:', '    $items = [1,', '      2,', '    ];',
        '    $f = fn($a) =>', '      $a + (int) 2;', '    return $x->f($x?->name) + C::$key + C::go("$x");', '  }', '}', ''];
    const template = ['<script>([😀])</script>\r<div>\ud800</div>', '<?php if ($x) { ?>',
        '<span>[x]</span>', '<?php echo "q\udc00 ($x) ?>";', '} ?>', '<?= $x ?>', 'tail'];
    for (const [label, top, lines, separator] of [
        ['program', 'Program', program, '\r\n'],
        ['template', 'Template', template, '\r'],
        ['stored breaks', 'Program', ['$x = [', '  1,', '  2', '];'], '\n'],
        ['LF inside a stored line', 'Program', ['$x = [\n  1,\n  2\n];'], '\n'],
        ['literal CR in a comment', 'Program', ['//😀\r$x = 1;', '$x = "a\ud800";'], '\r'],
        ['switch and continuations', 'Program', ['try', '{', '  switch ($x) {', '    case 1:', '      while ($x):',
            '        if ($x):', '          print "a', 'b";', '        elseif ($y):', '          echo 3;',
            '        else:', '          echo 4;', '        endif;', '      endwhile;', '    default:',
            '      break;', '  }', '}', 'catch (X $e) {', '} finally {}'], '\n'],
        ['heredoc', 'Program', ['$x = <<<\ud800tag', 'hi😀\udc00', '  \ud800tag;', '$y = \'ok\';'], '\r\n'],
        ['empty template', 'Template', [''], '\n'],
        ['recovered array', 'Program', ['$x = [', '  "😀\ud800",', ''], '\r\n'],
        ['unfinished block in template', 'Template', ['<p>😀</p>', '<? if ($ok) {', 'echo 1;', ''], '\r\n'],
    ]) {
        const mode = modes[top], source = lines.join(separator);
        const state = stateFor(lines, [EditorState.lineSeparator.of('|'), mode]);
        assert.deepEqual(state.doc.toJSON(), lines);
        const before = snapshot(state);
        const insert = label === 'recovered array' ? '];' : label === 'unfinished block in template' ? '} ?>' : null;
        let repair;
        if (insert !== null) {
            const at = state.doc.length;
            const edited = complete(state.update({changes: {from: at, insert}}).state);
            const restored = complete(edited.update({changes: {from: at, to: edited.doc.length}}).state);
            assert.deepEqual(snapshot(restored), before);
            repair = {insert: units(insert), snapshot: snapshot(edited)};
        }
        emit({kind: 'source', label, top, lines: lines.map(units), rawUnits: units(source),
            rawStrict: raw(mode.parser.configure({strict: true}), source),
            rawRecovering: raw(mode.parser, source), snapshot: before, repair});
    }

    // Query explicit quote insertion without installing the input handler.
    for (const [top, input, quote] of [
        ['Program', '$x = b|;', '"'], ['Program', '$x = B|;', "'"], ['Program', '$x = c|;', '"'],
        ['Program', '$x = $b|;', '"'], ['Program', '$x = "😀\ud800 | more";', '"'],
        ['Program', '$x = |"😀\udc00";', '"'], ['Template', '<?= B| ?>', '"'],
    ]) {
        const at = input.indexOf('|'), source = input.replace('|', '');
        const state = complete(EditorState.create({doc: Text.of([source]), selection: {anchor: at}, extensions: modes[top]}));
        const result = insertBracket(state, quote);
        emit({kind: 'quote', top, source: units(source), at, quote: units(quote),
            result: result ? [units(result.newDoc.toString()), result.newSelection.main.head] : null});
    }

    const alternate = defineLanguageFacet({probe: 'alternate'});
    const strict = modes.Program.configure({strict: true});
    const marked = strict.configure({props: [
        languageDataProp.add(t => t.isTop ? alternate : undefined),
        marker.add(t => t.isTop ? 7 : t.name === 'String' ? 8 : undefined),
        styleTags({String: tags.labelName}),
    ]});
    const noData = strict.configure({props: [languageDataProp.add(t => t.isTop ? null : undefined)]});
    const slot = new Compartment();
    const lines = ['// 😀\r', 'echo "😀\ud800";', '$x = [', '  1,', '];'];
    const start = stateFor(lines, [EditorState.lineSeparator.of('|'), slot.of([modes.Template, strict, Prec.high(strict)]),
        phpLanguage.data.of({probe: 'stock'}), alternate.of({probe: 'installed'})]);
    assert.equal(start.facet(language), strict);
    const from = start.doc.line(2).from + 'echo "'.length;
    const edited = complete(start.update({changes: {from, to: from+1, insert: '\\'},
        effects: slot.reconfigure([marked, strict, modes.Template])}).state);
    const cleared = complete(edited.update({effects: slot.reconfigure([noData, strict, modes.Template])}).state);
    emit({kind: 'configured', lines: lines.map(units), stock: snapshot(start), edit: [from, from+1, units('\\')],
        configured: snapshot(edited), noData: metadata(cleared)});

    const handles = {Program: strict, Template: modes.Template.configure({strict: true}),
        JSON: jsonLanguage.configure({strict: true})};
    const p = ['//😀\r', 'echo "\ud800";'], t = ['<div>😀</div>', '<?php echo "\udc00"; ?>'];
    const badP = [p[0], p[1] + ' ['], badT = ['<p>😀</p>', '<?php echo "\udc00" + ; ?>'];
    function checkSwitch(from, to, before, proposal, accepted, hook, succeeds) {
        const slot = new Compartment(), extensions = [slot.of(handles[from] ?? [])];
        if (hook === 'read') extensions.push(EditorState.transactionFilter.of(tr => { void tr.state; return tr; }));
        if (hook === 'reject') extensions.push(EditorState.changeFilter.of(() => false));
        if (hook === 'replace') extensions.push(EditorState.transactionFilter.of(tr => [
            {effects: tr.effects},
            {changes: {from: 0, to: tr.startState.doc.length, insert: Text.of(accepted)}, selection: {anchor: 1}},
        ]));
        const initial = EditorState.create({doc: Text.of(before), extensions});
        const start = handles[from] ? complete(initial) : initial;
        const retained = syntaxTree(start);
        let phase = 'prepare', outcome;
        try {
            const tr = start.update({effects: from === to ? undefined : slot.reconfigure(handles[to])},
                {changes: {from: 0, to: start.doc.length, insert: Text.of(proposal)}, selection: {anchor: 1}});
            phase = 'state';
            const result = complete(tr.state);
            assert.equal(result.facet(language), handles[to]);
            assert.deepEqual(result.doc.toJSON(), accepted);
            assert.equal(result.selection.main.head, tr.newSelection.main.head);
            outcome = {nodes: nodes(syntaxTree(result)), head: result.selection.main.head};
        } catch (error) {
            outcome = {phase, offset: strictOffset(error)};
        }
        assert.equal('nodes' in outcome, succeeds, JSON.stringify({from, to, hook, outcome}));
        assert.equal(syntaxTree(start), retained);
        assert.deepEqual(start.doc.toJSON(), before);
        emit({kind: 'switch', from, to, before: before.map(units), proposal: proposal.map(units),
            accepted: accepted.map(units), hook, outcome});
    }
    for (const [from, to, before, valid, invalid] of [
        ['JSON', 'Program', ['["😀"]'], p, badP],
        ['Program', 'Template', p, t, badT],
        ['Template', 'Program', t, p, badP],
        ['Template', 'JSON', t, ['["😀"]'], ['["😀", ]']],
        ['Program', 'Program', p, ['echo "😀\ud800";'], ['echo "😀\ud800" + ;']],
        ['bare', 'Program', p, ['echo "😀";'], badP],
        ['bare', 'Template', t, ['<p>😀</p>', '<?= 1 ?>'], badT],
    ]) {
        for (const hook of [null, 'read']) for (const lines of [valid, invalid]) {
            checkSwitch(from, to, before, lines, lines, hook, lines === valid);
        }
    }
    // A newly installed parse field also initializes on the old document.
    checkSwitch('bare', 'Program', badP, p, p, null, false);
    checkSwitch('bare', 'Template', badT, t, t, 'read', false);
    checkSwitch('bare', 'Program', p, badP, p, 'reject', true);
    checkSwitch('bare', 'Program', badP, p, badP, 'reject', false);
    checkSwitch('Template', 'Program', t, badP, p, 'replace', true);
    checkSwitch('Template', 'Program', t, p, badP, 'replace', false);
    for (const [top, lines] of [['Program', badP], ['Template', badT]]) {
        let offset;
        assert.throws(() => stateFor(lines, handles[top]), error => {
            offset = strictOffset(error);
            return true;
        });
        emit({kind: 'initial', top, lines: lines.map(units), offset});
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
