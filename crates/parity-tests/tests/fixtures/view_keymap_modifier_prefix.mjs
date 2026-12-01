// Capture scoped key dispatch, without reading layout or drawing.
import {EditorView, keymap, runScopeHandlers} from '@codemirror/view';

const prefix = {key: 'k', keyCode: 75, ctrlKey: true};
const enter = {key: 'Enter', keyCode: 13};
const capsLock = {key: 'CapsLock', keyCode: 20};
const altGraph = {key: 'AltGraph', keyCode: 225, ctrlKey: true, altKey: true};
const cases = [
    ['no-prefix', [capsLock, altGraph, enter]],
    ['caps-lock', [prefix, capsLock, enter, enter]],
    ['alt-graph', [prefix, altGraph, enter, enter]],
    ['shift', [prefix, {key: 'Shift', keyCode: 16, shiftKey: true}, enter]],
    ['num-lock', [prefix, {key: 'NumLock', keyCode: 144}, enter]],
    ['wrong-key', [prefix, {key: 'x', keyCode: 88}, enter]],
];

const calls = [];
const view = new EditorView({
    doc: '',
    extensions: keymap.of([{
        scope: 'panel',
        key: 'Ctrl-k Enter',
        run() {
            calls.push('complete');
            return true;
        },
        stopPropagation: true,
    }]),
});
try {
    globalThis.nativeSupport = cases.map(([name, keys]) => JSON.stringify({
        name,
        keys,
        results: keys.map(key => {
            calls.length = 0;
            const event = new KeyboardEvent('keydown', key);
            if (event.keyCode !== key.keyCode) throw new Error(`Missing keyCode for ${key.key}`);
            const handled = runScopeHandlers(view, event, 'panel');
            return {handled, stopped: event.cancelBubble, calls: [...calls]};
        }),
    }));
} finally {
    view.destroy();
}
