import {driveBrowser} from '../../host-probes/x11/browser-driver.mjs';

export default function capture(chrome, args, url) {
    return driveBrowser(chrome, args, url, async ({page, evaluate, ready}) => {
        await ready('controls');
        const mouse = (type, point, button = 'none', buttons = 0) =>
            page('Input.dispatchMouseEvent', {type, ...point, button, buttons, clickCount: 1});
        const outside = {x: 0, y: 0};
        const count = await evaluate('controls.steps');
        for (let index = 0; index < count; index++) {
            const point = await evaluate(`controls.prepare(${index})`);
            await evaluate('controls.button(false)');
            await mouse('mousePressed', point, 'left', 1);
            await evaluate('controls.button(true)');
            // Release outside the button so Find Next does not change the selection.
            await mouse('mouseMoved', outside, 'none', 1);
            await mouse('mouseReleased', outside, 'left');
            await evaluate('controls.button(false)');
        }
        await evaluate('controls.finish()');
    });
}
