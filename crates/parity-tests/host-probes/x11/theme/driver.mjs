import assert from 'node:assert/strict';
import {driveBrowser} from '../browser-driver.mjs';

// Verify that the sampled colors are visible in Chromium's compositor output.
// The private X11 replay obtains them independently from the GPUI window.
export default (chrome,args,url) => driveBrowser(chrome,args,url,async ({page,evaluate,ready}) => {
    assert.equal((await page('Browser.getVersion')).product, 'Chrome/159.0.8154.6');
    await ready('themeScene');
    const click = async name => {
        const [x,y] = await evaluate(`themeScene.${name}()`);
        for (const type of ['mousePressed','mouseReleased']) {
            await page('Input.dispatchMouseEvent',{type,x,y,button:'left',clickCount:1});
        }
    };
    for (const label of ['initial','no-skip','restyled','peer','field','light','light-peer','refocus']) {
        if (label==='field' || label==='refocus') await click(label==='field'?'field':'body');
        if (label==='peer' || label==='light' || label==='light-peer') {
            await evaluate(`themeScene.${label==='light-peer'?'lightPeer':label}()`);
        }
        if (label==='restyled') await evaluate('themeScene.restyleStack()');
        if (label==='no-skip') await evaluate('themeScene.disableSkipInk()');
        await evaluate('new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)))');
        const checks = ['no-skip','restyled'].includes(label) ? [] : await evaluate(`themeScene.sample(${JSON.stringify(label)})`);
        const {data} = await page('Page.captureScreenshot',{format:'png'});
        await evaluate(`(async () => {
            const img=new Image(); img.src='data:image/png;base64,${data}'; await img.decode();
            const canvas=document.createElement('canvas'); canvas.width=img.width; canvas.height=img.height;
            const ctx=canvas.getContext('2d',{willReadFrequently:true}); ctx.drawImage(img,0,0);
            for (const [x,y,to,bottom,rgb,role] of ${JSON.stringify(checks)}) {
                const {data}=ctx.getImageData(x,y,to-x,bottom-y);
                let hits=0;
                for(let i=0;i<data.length;i+=4) if ((data[i]<<16 | data[i+1]<<8 | data[i+2])===parseInt(rgb,16)) hits++;
                if (!hits || (role==='outline' && (rgb==='ffffff') !== (hits===(to-x)*(bottom-y))))
                    throw Error('${label}: missing '+role+' #'+rgb+' at '+[x,y,to,bottom]+' nearby RGBA: '+[...ctx.getImageData(x,y-2,1,6).data]);
            }
            if (['initial','light','no-skip','restyled'].includes('${label}')) themeScene.inspectInk(ctx,'${label}');
        })()`);
    }
    await evaluate('themeScene.done()');
});
