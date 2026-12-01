import {driveBrowser} from './browser-driver.mjs';

export default function drive(chrome, args, url) {
    return driveBrowser(chrome, args, url, async ({page, evaluate, ready}) => {
        await ready('bidiOracle');
        const {x,y} = await evaluate('bidiOracle.hit()');
        for (const type of ['mousePressed','mouseReleased']) {
            await page('Input.dispatchMouseEvent',{type,x,y,button:'left',clickCount:1});
        }
        await evaluate('bidiOracle.report("mouse")');
        async function arrow(right, shift = false) {
            const key = right ? 'ArrowRight' : 'ArrowLeft';
            const windowsVirtualKeyCode = right ? 39 : 37;
            for (const type of ['keyDown','keyUp']) {
                await page('Input.dispatchKeyEvent',{type,key,code:key,windowsVirtualKeyCode,modifiers:shift ? 8 : 0});
            }
            await evaluate(`bidiOracle.report(${JSON.stringify(right ? 'right' : 'left')})`);
        }
        await arrow(true);
        await arrow(false,true);
        await evaluate('bidiOracle.sample()');
        await arrow(false);
        await arrow(false);
        await arrow(true);
        await arrow(true);
        await arrow(true);
        await arrow(false,true);
        await arrow(false,true);
        await evaluate('bidiOracle.split()');
        await evaluate('bidiOracle.finish()');
    });
}
