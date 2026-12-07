import assert from 'node:assert/strict';
import {driveBrowser} from '../browser-driver.mjs';

export default (chrome,args,url) => driveBrowser(chrome,args,url,async ({page,evaluate,ready}) => {
    await ready('remountProbe');
    const at = await evaluate('remountProbe.point()');
    const pointer = type => page('Input.dispatchMouseEvent',{type,...at,button:'left',clickCount:1});
    await pointer('mousePressed');
    assert.ok(await evaluate('remountProbe.replaced()'), 'mousedown must replace the panel before release');
    await pointer('mouseReleased');
    await evaluate('remountProbe.finish()');
});
