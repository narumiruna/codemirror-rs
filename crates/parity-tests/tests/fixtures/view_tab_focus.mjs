// Capture with capture_browser_fixture.mjs and @codemirror/view.
import {EditorState} from '@codemirror/state';
import {EditorView, keymap} from '@codemirror/view';

const tab = [9, 'Tab'], back = [9, 'Tab', true], escape = [27, 'Escape'];
const shift = [16, 'Shift', true], caps = [20, 'CapsLock'], letter = [65, 'a'];
const key = (time, event, cancel) => ({time, event, cancel});
const mode = (time, value) => ({time, mode: value});
const scenarios = [
    {name: 'Escape lets Tab and Shift-Tab use host focus', steps: [
        key(0, tab), key(100, escape), key(101, tab), key(200, shift),
        key(2100, back), key(2101, tab),
    ]},
    {name: 'nonmodifier key clears temporary mode but modifiers do not', steps: [
        key(0, escape), key(1, caps), key(2, tab), key(3, letter), key(4, back),
    ]},
    {name: 'a handled or canceled Escape must not arm mode', steps: [
        key(0, escape, 'handle'), key(1, tab), key(2, escape, 'prevent'), key(3, back),
    ]},
    {name: 'temporary mode lasts through its exact deadline', steps: [
        mode(0, 300), key(300, tab), key(301, back), key(302, tab),
    ]},
    {name: 'temporary requests do not replace permanent mode', steps: [
        mode(0, true), mode(1, 10), key(12, letter), key(13, escape),
        {time: 3000, replace: true}, key(3001, back), mode(3002, false), key(3003, tab),
    ]},
    {name: 'toggle turns off a retained expired mode before enabling it again', steps: [
        mode(0, 10), mode(12, null), key(13, tab), mode(14, null), key(15, back),
    ]},
    {name: 'suppressed Tab does not consume a key sequence', steps: [
        key(0, [75, 'k']), mode(1, 10), key(2, tab), key(3, letter), key(4, back),
    ]},
    {name: 'state replacement retains an active temporary window', steps: [
        key(0, escape), {time: 20, replace: true}, key(21, back), key(2001, tab),
    ]},
];

function run({name, steps}) {
    let trace, cancel;
    const extensions = [EditorView.domEventObservers({keydown() { trace.push('observe'); }}),
        EditorView.domEventHandlers({keydown(event) {
            trace.push('handle');
            if (event.key === 'Escape') {
                if (cancel === 'prevent') event.preventDefault();
                return cancel === 'handle';
            }
            return false;
        }}),
        keymap.of(['Tab', 'Shift-Tab', 'k a'].map(key => ({key, run() {
            trace.push(key);
            return true;
        }})))];
    const view = new EditorView({parent: document.body, doc: 'a😀b', extensions});
    const currentTime = Date.now;
    const results = [];
    try {
        for (const step of steps) {
            Date.now = () => 10000 + step.time;
            if ('mode' in step) {
                if (step.mode === null) view.setTabFocusMode();
                else view.setTabFocusMode(step.mode);
            } else if (step.replace) {
                view.setState(EditorState.create({doc: 'new😀', extensions}));
            } else {
                const [keyCode, key, shiftKey = false] = step.event;
                // Synthetic keydown checks routing and default prevention, not actual focus movement.
                const event = new KeyboardEvent('keydown', {key, keyCode, shiftKey,
                    bubbles: true, cancelable: true});
                trace = [];
                cancel = step.cancel;
                view.contentDOM.dispatchEvent(event);
                results.push({prevented: event.defaultPrevented, trace});
            }
        }
        return {name, steps, results};
    } finally {
        Date.now = currentTime;
        view.destroy();
    }
}

globalThis.nativeSupport = scenarios.map(spec => JSON.stringify(run(spec)));
