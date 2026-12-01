import {driveBrowser} from '../../../parity-tests/host-probes/x11/browser-driver.mjs';

export default function capture(chrome, args, url) {
    return driveBrowser(chrome, args, url, async ({page, evaluate, ready}) => {
        await ready('lintActions');
        const point = await evaluate('lintActions.start()');
        await page('Input.dispatchMouseEvent', {type: 'mouseMoved', ...point});
        await evaluate('lintActions.prepare("live", "pointer press", "mousedown", 0)');
        await page('Input.dispatchMouseEvent', {type: 'mousePressed', ...point, button: 'left', buttons: 1, clickCount: 1});
        await evaluate('lintActions.record()');
        await evaluate('lintActions.prepare("live", "pointer release", "click", 20)');
        await page('Input.dispatchMouseEvent', {type: 'mouseReleased', ...point, button: 'left', buttons: 0, clickCount: 1});
        await evaluate('lintActions.record()');
        await evaluate('lintActions.finish()');
    });
}
