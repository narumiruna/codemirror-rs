import {driveBrowser} from './browser-driver.mjs';

export default function capture(chrome,args,url) {
    return driveBrowser(chrome,args,url,async ({page,evaluate,ready}) => {
        await ready('gutterProbe');
        const observe = label => evaluate(`gutterProbe.settle().then(() => gutterProbe.report(${JSON.stringify(label)}))`);
        async function click(label) {
            const point = await evaluate(`gutterProbe.${label}()`);
            await page('Input.dispatchMouseEvent',{type:'mousePressed',button:'left',clickCount:1,...point});
            await page('Input.dispatchMouseEvent',{type:'mouseReleased',button:'left',clickCount:1,...point});
            await observe(label);
        }
        await evaluate('gutterProbe.settle().then(() => gutterProbe.sample())');
        await observe('initial');
        await click('number');
        await click('fold');
        await click('unfold');
        const event = {key:'F2',code:'F2',windowsVirtualKeyCode:113};
        await page('Input.dispatchKeyEvent',{type:'rawKeyDown',...event});
        await page('Input.dispatchKeyEvent',{type:'keyUp',...event});
        await observe('edit');
        await evaluate('gutterProbe.finish()');
    });
}
