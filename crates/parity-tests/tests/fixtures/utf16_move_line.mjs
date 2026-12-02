// node crates/parity-tests/tests/fixtures/utf16_move_line.mjs <archive directory>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

const H = '\ud83d', L = '\ude00';
// Endpoints are [one-based stored line, UTF-16 column]. Omit the head for a caret.
const cases = [
    {name: 'move up from inside a surrogate pair past a lone high surrogate', dir: 'up',
        lines: [H + 'x', 'a😀b', 'end'], ranges: [[[2, 2]]]},
    {name: 'move down from inside a surrogate pair past a lone low surrogate', dir: 'down',
        lines: ['א😀ב', L, 'end'], ranges: [[[1, 2]]]},
    {name: 'move a reversed multiline range ending exactly at the next line start', dir: 'up',
        lines: ['top', '😀x', 'y', 'end'], ranges: [[[4, 0], [2, 1]]]},
    {name: 'clamp the endpoint at the old document end after moving down', dir: 'down',
        lines: ['top', 'x😀', 'end'], ranges: [[[2, 1], [3, 0]]]},
    {name: 'move down over the trailing blank line', dir: 'down',
        lines: ['x', '😀', ''], ranges: [[[2, 0], [3, 0]]]},
    {name: 'move up over the leading blank line', dir: 'up',
        lines: ['', L, 'x'], ranges: [[[2, 0], [2, 1], true]]},
    {name: 'move a blank line down', dir: 'down',
        lines: ['top', '', '😀', 'end'], ranges: [[[2, 0]]]},
    {name: 'move across equal blank lines and still record edits', dir: 'up',
        lines: ['', '', ''], ranges: [[[2, 0]]]},
    {name: 'move across equal lines with lone surrogates and still record edits', dir: 'down',
        lines: [L + 'a', L + 'a'], ranges: [[[1, 1]]]},
    {name: 'merge touching lines and keep all four ranges in the block', dir: 'up',
        lines: ['top', '😀x', 'y', 'zw', 'end'],
        ranges: [[[2, 0]], [[2, 2]], [[3, 0], [4, 0], true], [[4, 1]]], main: 2},
    {name: 'move adjacent selected lines together down', dir: 'down',
        lines: ['top', 'ab', 'xy', '😀', 'end'], ranges: [[[2, 1]], [[3, 2], [3, 0]]], main: 1},
    {name: 'move two disjoint blocks down', dir: 'down',
        lines: ['a', '😀', 'b', L, 'c'], ranges: [[[1, 1]], [[3, 0]]], main: 1},
    {name: 'discard the blocked top range and keep the old primary index', dir: 'up',
        lines: ['a', '😀', 'c', H, 'e', 'f'], ranges: [[[1, 1]], [[3, 0]], [[5, 1]]], main: 1},
    {name: 'discard the blocked bottom range leaving an invalid primary in JS', dir: 'down',
        lines: ['a', '😀', 'c', L, 'e'], ranges: [[[1, 0]], [[3, 1]], [[5, 1]]], main: 2},
    {name: 'all ranges blocked by an adjacent block at the top', dir: 'up',
        lines: ['a', 'b', 'c'], ranges: [[[1, 1]], [[2, 1]]], main: 1},
    {name: 'all ranges blocked by an adjacent block at the bottom', dir: 'down',
        lines: ['a', 'b', 'c', ''], ranges: [[[3, 1]], [[4, 0]]], main: 1},
    {name: 'empty document', dir: 'up', lines: [''], ranges: [[[1, 0]]]},
    {name: 'read-only state moving up', dir: 'up', lines: ['a', '😀'], ranges: [[[2, 1]]], readOnly: true},
    {name: 'read-only state moving down', dir: 'down', lines: ['😀', 'b'], ranges: [[[1, 1]]], readOnly: true},
    {name: 'only reparse literal CRLF, CR, and LF in the moved neighbor', dir: 'down',
        lines: ['x\ny\rz', 'a\r\nb\rc\n' + H, 'end'], ranges: [[[1, 2]]]},
    {name: 'default separator coalesces a content CR with the appended LF', dir: 'down',
        lines: ['xy', 'a\r', 'tail'], ranges: [[[1, 1]]]},
    {name: 'explicit LF retains a content CR with the inserted break', dir: 'down', separator: '\n',
        lines: ['xy', 'a\r'], ranges: [[[1, 1]]]},
    {name: 'explicit CRLF retains lone CR and LF in the moved neighbor', dir: 'up', separator: '\r\n',
        lines: ['a\n' + H + '\r', 'xyz', L], ranges: [[[2, 0], [2, 3]]]},
    {name: 'explicit CRLF reparses CRLF in the moved neighbor', dir: 'down', separator: '\r\n',
        lines: ['ab', 'a\r\n' + L, 'tail'], ranges: [[[1, 1]]]},
    {name: 'reject a reparsed move when old-width selection is beyond the new document', dir: 'down',
        separator: '\r\n', lines: ['xy', 'a\r\nb'], ranges: [[[1, 2]]], invalid: true},
    {name: 'custom separator reparses inside a moved neighbor but not a selected line', dir: 'up',
        separator: '::', lines: ['a::\r\n' + L, 'b::😀', 'end'], ranges: [[[2, 4]]]},
    {name: 'custom separator matches across the concatenation boundary', dir: 'down',
        separator: 'aa', lines: ['xy', 'za', 'end'], ranges: [[[1, 0]]]},
    {name: 'custom separator contains a lone surrogate', dir: 'up', separator: H + ':',
        lines: ['a' + H + ':b' + L, '😀', 'tail'], ranges: [[[2, 1]]]},
];

const lineCases = [
    {name: 'select adjacent ranges, retain a distinct final block and reset main', op: 'select',
        lines: ['a😀', '', H, 'ignored', 'last', ''], ranges: [[[1, 2]], [[4, 0], [3, 0]], [[6, 0]]], main: 2},
    {name: 'select only first line when range ends at the next start', op: 'select',
        lines: ['x\r', '😀'], ranges: [[[2, 0], [1, 0]]], readOnly: true},
    {name: 'select line in the empty document', op: 'select', lines: [''], ranges: [[[1, 0]]]},
    {name: 'copy top with disjoint stored blocks', op: 'copyUp',
        lines: ['😀', H, '', 'a', L], ranges: [[[1, 1], [3, 0], true], [[5, 1]]], main: 1},
    {name: 'copy bottom with two carets in the same block', op: 'copyDown',
        lines: ['a😀b', H, 'tail'], ranges: [[[1, 2]], [[2, 1]]], main: 1},
    {name: 'copy top in empty document', op: 'copyUp', lines: [''], ranges: [[[1, 0]]]},
    {name: 'copy bottom when caret is at insertion boundary', op: 'copyDown',
        lines: ['a', 'b', 'c'], ranges: [[[2, 0]]]},
    {name: 'copy with custom separator reparsing internal separators but not stored LF', op: 'copyUp',
        lines: ['a::' + H, 'b\r\n', 'c'], ranges: [[[1, 1], [3, 0]]], separator: '::'},
    {name: 'copy with explicit CRLF into a block with LF content', op: 'copyDown',
        lines: ['x\n', 'y\r\n😀', 'z'], ranges: [[[1, 0], [2, 4]]], separator: '\r\n'},
    {name: 'copy merges content CR with appended default LF', op: 'copyDown',
        lines: ['a\r', 'b'], ranges: [[[1, 1]]]},
    {name: 'copy read-only text', op: 'copyUp', lines: ['x'], ranges: [[[1, 1]]], readOnly: true},
    {name: 'delete top and middle blocks', op: 'delete', lines: ['a😀', 'b', 'c', H, 't'],
        ranges: [[[1, 2]], [[3, 1], [3, 0]]], main: 1, moves: [[2, 1], [4, 1]]},
    {name: 'delete all lines and normalize colliding moved carets', op: 'delete',
        lines: ['x', H, L], ranges: [[[1, 0]], [[2, 1]], [[3, 1]]], main: 2, moves: [[2, 1], [3, 1], [3, 1]]},
    {name: 'delete separated empty and final blocks, retain moved affinity', op: 'delete',
        lines: ['x', '', '😀', 'end'], ranges: [[[2, 0]], [[4, 2]]], moves: [[3, 1], [4, 3]], main: 1},
    {name: 'delete the empty document', op: 'delete', lines: [''], ranges: [[[1, 0]]], moves: [[1, 0]]},
    {name: 'delete read-only text without requesting movement', op: 'delete',
        lines: ['x'], ranges: [[[1, 1]]], readOnly: true},
    {name: 'split at surrogate interior and replace reversed selection', op: 'split',
        lines: ['😀', L + 'b', 'tail'], ranges: [[[1, 1]], [[2, 2], [2, 0]]], separator: '::', main: 1},
    {name: 'split is blocked when read-only', op: 'split', lines: [H], ranges: [[[1, 1]]], readOnly: true},
    {name: 'insert configured separator even when read-only', op: 'newline',
        lines: [H + 'x', '😀', 'tail'], ranges: [[[1, 1]], [[3, 2], [2, 1]]], separator: '\r\n', main: 1, readOnly: true},
    {name: 'insert custom surrogate separator into empty text', op: 'newline',
        lines: [''], ranges: [[[1, 0]]], separator: H + ':'},
    {name: 'keep tabs and Unicode indentation but do not copy NEL', op: 'keepIndent',
        lines: ['\t \u00a0\ufeff' + H, '\u0085x', ' foo'], ranges: [[[1, 5]], [[2, 1]], [[3, 4], [3, 2]]], main: 2},
    {name: 'keep indent from earlier stored line of a reversed selection', op: 'keepIndent',
        lines: ['  x', '\ty', 'z'], ranges: [[[2, 1], [1, 2]]], separator: '::', readOnly: true},
    {name: 'keep literal CR/LF whitespace with explicit non-newline separator', op: 'keepIndent',
        lines: ['\r\n\u2028 x', 'tail'], ranges: [[[1, 5]]], separator: '::'},
    {name: 'keep indent throws if reparsing shrinks the insertion below caret', op: 'keepIndent',
        lines: ['\r\n\r\n'], ranges: [[[1, 4]]], invalid: true},
    {name: 'indent each line once even with multiple carets and surrogate interiors', op: 'indentMore',
        lines: ['a😀', H, 'skip', ''], ranges: [[[1, 0]], [[1, 2], [3, 0]], [[4, 0]]], main: 1},
    {name: 'insert indents using two tabs with an explicit separator', op: 'indentMore',
        lines: ['a\nb', L], ranges: [[[1, 1], [2, 1]]], separator: '::', indent: '\t\t', tab: 6},
    {name: 'dedent a tab to spaces and retain common prefixes', op: 'indentLess',
        lines: ['\t' + H, '    ' + L, '  \t x'], ranges: [[[1, 2]], [[2, 1], [3, 2]]], tab: 8},
    {name: 'dedent into a tab plus a remainder of spaces', op: 'indentLess',
        lines: ['\t\t x', '\u00a0\t\u00a0😀'], ranges: [[[1, 3]], [[2, 4]]], indent: '\t', tab: 5},
    {name: 'dedent ECMAScript whitespace with a non-ASCII indent unit', op: 'indentLess',
        lines: ['\ufeff \u00a0 x', '\u0085x'], ranges: [[[1, 2], [2, 2]]], indent: '\u00a0'},
    {name: 'dedent dispatches if there are no changes', op: 'indentLess', lines: ['', H], ranges: [[[2, 1]]]},
    {name: 'ignore indentation on a read-only document', op: 'indentMore', lines: ['x'], ranges: [[[1, 0]]], readOnly: true},
    {name: 'Tab inserts at carets even in a read-only state', op: 'insertTab',
        lines: ['😀', L], ranges: [[[1, 1]], [[2, 1]]], readOnly: true},
    {name: 'a nonempty selection makes Tab indent all touched lines', op: 'insertTab',
        lines: ['a😀', 'y', 'z'], ranges: [[[1, 2], [1, 3]], [[3, 0]]], indent: '   '},
    {name: 'a nonempty range makes Tab respect the read-only state', op: 'insertTab',
        lines: [H], ranges: [[[1, 0], [1, 1]]], readOnly: true},
    {name: 'a literal Tab is reparsed if it is the configured separator', op: 'insertTab',
        lines: [H, 'a\tb'], ranges: [[[1, 1]], [[2, 1]]], separator: '\t'},
    {name: 'document start replaces every range with one caret', op: 'cursorDocStart',
        lines: [H, 'א😀ב'], ranges: [[[1, 0]], [[2, 2]]], main: 1},
    {name: 'document end dispatches even when a caret is already at EOF', op: 'cursorDocEnd',
        lines: ['', L], ranges: [[[2, 1]]], readOnly: true},
    {name: 'extend only primary selection backward from a pair interior', op: 'selectDocStart',
        lines: ['x', '😀', L], ranges: [[[1, 1]], [[2, 1]]], main: 1},
    {name: 'extend only the primary reversed range forward', op: 'selectDocEnd',
        lines: [H + 'x', 'a😀'], ranges: [[[1, 1]], [[2, 2], [2, 0]]], main: 1},
    {name: 'select all retains literal CR/LF and stored breaks without reveal', op: 'selectAll',
        lines: [H + '\r\n', '', L], ranges: [[[3, 0], [3, 1]]], separator: '::', readOnly: true},
    {name: 'simplify multi-selection keeps primary metadata', op: 'simplifySelection',
        lines: ['😀x', '', L], ranges: [[[1, 1]], [[3, 0], [3, 1], true]], main: 1},
    {name: 'simplify single range collapses to its head', op: 'simplifySelection',
        lines: ['😀', '', L], ranges: [[[3, 1], [1, 1]]]},
    {name: 'simplify single caret is unhandled', op: 'simplifySelection', lines: [''], ranges: [[[1, 0]]]},
    {name: 'line start collapses a reversed range to its head line', op: 'cursorLineStart',
        lines: ['😀', 'x', L], ranges: [[[3, 1], [2, 1]], [[1, 0]]], main: 1},
    {name: 'line end responds to association-only change', op: 'cursorLineEnd',
        lines: ['x\r', ''], ranges: [[[1, 2]], [[2, 0]]], main: 1},
    {name: 'line start extends after swapping an undirectional range', op: 'selectLineStart',
        lines: [H + 'x', '😀'], ranges: [[[1, 1], [2, 1], true]]},
    {name: 'line end extends from reversed and secondary ranges', op: 'selectLineEnd',
        lines: ['x\ny', 'א😀ב', L], ranges: [[[2, 3], [2, 2]], [[3, 0]]], readOnly: true},
];

const boundaryCases = [
    {name: 'Home uses end of indentation from inside content', op: 'cursorBoundary', dir: 'up', boundary: {},
        lines: ['\t \u00a0א😀b'], ranges: [[[1, 5]]]},
    {name: 'Home uses block start when already at end of indentation', op: 'cursorBoundary', dir: 'up', boundary: {},
        lines: ['\t \u00a0א😀b'], ranges: [[[1, 3]]]},
    {name: 'Home only examines the first hundred indentation units', op: 'cursorBoundary', dir: 'up', boundary: {},
        lines: [' '.repeat(110) + L], ranges: [[[1, 110]]]},
    {name: 'Home at a wrap retries the full block before checking indent', op: 'cursorBoundary', dir: 'up',
        boundary: {wrap: [[5, 5, -1]]}, lines: ['  a😀' + H + 'b'], ranges: [[[1, 5]]]},
    {name: 'End at a wrap retries the full line block, not the stored line', op: 'cursorBoundary', dir: 'down',
        boundary: {wrap: [[3, 3, -1]], block: [0, 8]}, lines: ['a😀', 'xyz', 'q'], ranges: [[[1, 3]]]},
    {name: 'End within a wrapped row keeps reported affinity', op: 'cursorBoundary', dir: 'down',
        boundary: {wrap: [[2, 3, -1]]}, lines: ['a😀' + L + 'b'], ranges: [[[1, 2]]]},
    {name: 'Shift-Home can flip an undirectional selection before measuring', op: 'selectBoundary', dir: 'up',
        boundary: {wrap: [[4, 3, -1]]}, lines: ['  a😀b'], ranges: [[[1, 4], [1, 6], true]]},
    {name: 'Shift-End composes two wrap endpoints with stored breaks', op: 'selectBoundary', dir: 'down',
        boundary: {wrap: [[1, 2, -1], [6, 7, 1]]}, lines: ['😀x', 'y😀z'], ranges: [[[1, 1]], [[2, 2]]], main: 1},
    {name: 'backward deletion at a wrap removes one UTF-16 unit with no fallback measurement', op: 'deleteBoundary', dir: 'up',
        boundary: {wrap: [[2, 2, -1]]}, lines: ['a😀b'], ranges: [[[1, 2]]]},
    {name: 'forward deletion before a wrap removes the units to that point', op: 'deleteBoundary', dir: 'down',
        boundary: {wrap: [[2, 4, -1]]}, lines: ['a😀b' + H + 'c'], ranges: [[[1, 2]]]},
    {name: 'delete selected text without any measurement', op: 'deleteBoundary', dir: 'up', boundary: {},
        lines: ['a😀b', L], ranges: [[[2, 1], [1, 2]]]},
    {name: 'read-only blocks measurement for deletion, not movement', op: 'deleteBoundary', dir: 'down', boundary: {},
        lines: ['a😀'], ranges: [[[1, 1]]], readOnly: true},
];

assert.equal(process.argv.length, 3, 'expected a directory of SHA-512-pinned npm archives');
const scratch = mkdtempSync(join(tmpdir(), 'utf16-move-line.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {EditorSelection, EditorState, Text, Transaction} = await load('@codemirror/state');
    const {moveLineUp, moveLineDown, selectLine, copyLineUp, copyLineDown, deleteLine, splitLine,
        insertNewline, insertNewlineKeepIndent, indentMore, indentLess, insertTab, cursorDocStart, cursorDocEnd, selectDocStart,
        selectDocEnd, selectAll, simplifySelection, cursorLineStart, cursorLineEnd, selectLineStart, selectLineEnd,
        cursorLineBoundaryForward, cursorLineBoundaryBackward, selectLineBoundaryForward, selectLineBoundaryBackward,
        deleteLineBoundaryForward, deleteLineBoundaryBackward} =
        await load('@codemirror/commands');
    const {indentUnit} = await load('@codemirror/language');
    const {EditorView} = await load('@codemirror/view');
    const commands = {select: selectLine, copyUp: copyLineUp, copyDown: copyLineDown, delete: deleteLine, split: splitLine,
        newline: insertNewline, keepIndent: insertNewlineKeepIndent, indentMore, indentLess, insertTab, cursorDocStart,
        cursorDocEnd, selectDocStart, selectDocEnd, selectAll, simplifySelection, cursorLineStart, cursorLineEnd, selectLineStart,
        selectLineEnd};
    const boundaryCommands = {cursorBoundary: [cursorLineBoundaryBackward,cursorLineBoundaryForward],
        selectBoundary: [selectLineBoundaryBackward,selectLineBoundaryForward],
        deleteBoundary: [deleteLineBoundaryBackward,deleteLineBoundaryForward]};
    const units = str => Array.from({length: str.length}, (_, i) => str.charCodeAt(i));
    const show = selection => ({main: selection.mainIndex, ranges: selection.ranges.map(r =>
        [r.anchor, r.head, r.assoc, r.bidiLevel, r.goalColumn ?? null, r.undirectional])});
    for (const {name, dir, op, lines, ranges, main = 0, readOnly = false, separator, invalid = false, moves,
        indent, tab, boundary} of [...cases, ...lineCases, ...boundaryCases]) {
        const doc = Text.of(lines);
        const at = ([line, col]) => doc.line(line).from + col;
        const selection = EditorSelection.create(ranges.map(([a, h = a, undirectional]) =>
            undirectional ? EditorSelection.undirectionalRange(at(a), at(h)) :
                EditorSelection.range(at(a), at(h), 5.5, 2, -1)), main);
        const extensions = [EditorState.allowMultipleSelections.of(true), EditorState.readOnly.of(readOnly)];
        if (separator !== undefined) extensions.push(EditorState.lineSeparator.of(separator));
        if (indent !== undefined) extensions.push(indentUnit.of(indent));
        if (tab !== undefined) extensions.push(EditorState.tabSize.of(tab));
        const state = EditorState.create({doc, selection, extensions});
        const command = boundary ? boundaryCommands[op][dir === 'down' ? 1 : 0] : op ? commands[op] : dir === 'up' ? moveLineUp : moveLineDown;
        const geometry = boundary ? [] : undefined;
        const row = {name, dir, op, lines: lines.map(units), before: show(state.selection), readOnly,
            separator: separator === undefined ? undefined : units(separator), moves: moves?.map(at), indent, tab, boundary, geometry};
        const blockAt = pos => {
            if (!boundary?.block) return doc.lineAt(pos);
            const [from,to] = boundary.block;
            return {from,to,length:to-from};
        };
        let tr, moved = 0;
        const run = () => command({state, lineWrapping: false, lineBlockAt(pos) {
            geometry?.push(['block',pos]);
            return blockAt(pos);
        }, moveToLineBoundary: boundary ? (range, forward, wrap = true) => {
            geometry.push(['measure',range.head,range.assoc,forward,wrap]);
            const target = wrap && boundary.wrap?.find(([head]) => range.head === head);
            if (target) return EditorSelection.cursor(target[1],target[2],2,6.5);
            const block = blockAt(range.head);
            return EditorSelection.cursor(forward ? block.to : block.from,forward ? 1 : -1);
        } : EditorView.prototype.moveToLineBoundary, moveVertically(range, forward, distance) {
            assert.equal(range, state.selection.ranges[moved], name);
            assert.equal(forward, true, name);
            assert.equal(distance, undefined, name);
            return EditorSelection.cursor(at(moves[moved++]), 1, 2, 10.5);
        }, dispatch(value) {
            assert.equal(tr, undefined, name);
            tr = value.startState ? value : state.update(value);
        }});
        if (invalid) {
            assert.throws(run, {name: 'RangeError', message: 'Selection points outside of document'});
            assert.equal(tr, undefined, name);
            row.invalid = true;
        } else {
            row.handled = run();
            assert.equal(row.handled, tr !== undefined, name);
            if (tr) {
                assert.equal(tr.selection, tr.newSelection, name);
                assert.equal(tr.newSelection, tr.state.selection, name);
                row.after = {
                    // Keep wire JSON in strings so lone surrogates can be decoded losslessly.
                    changes: JSON.stringify(tr.changes.toJSON()),
                    inverse: JSON.stringify(tr.changes.invert(doc).toJSON()),
                    lines: tr.newDoc.toJSON().map(units),
                    selection: show(tr.newSelection),
                    hasMain: tr.newSelection.main !== undefined,
                    scroll: tr.scrollIntoView,
                    event: tr.annotation(Transaction.userEvent),
                    announce: boundary ? tr.effects.filter(e => e.is(EditorView.announce)).map(e => units(e.value)) : undefined,
                };
            }
        }
        assert.equal(moved, moves?.length ?? 0, name);
        console.log(JSON.stringify(row));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
