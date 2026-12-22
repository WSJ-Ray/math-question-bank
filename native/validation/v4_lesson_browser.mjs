// Real Chromium, shipped desktop assets and buttons, synthetic read-only API responses.
// Run: CHROMIUM_PATH=/path/to/chromium node native/validation/v4_lesson_browser.mjs
// Playwright must be available to Node's require() lookup.
import assert from 'node:assert/strict';
import {readFile} from 'node:fs/promises';
import {createRequire} from 'node:module';
const {chromium} = createRequire(import.meta.url)('playwright');
const root = new URL('../../', import.meta.url);
const manifest = new Map((await readFile(new URL('native/ui_assets.txt', root), 'utf8')).trimEnd().split(/\r?\n/).map(line => {
    const [type, name] = line.split('\t');
    return [name === 'index.html' ? '/' : '/static/' + name, {type, file: new URL('static/' + name, root)}];
}));
const q = [
    {id:41, seq_num:8, question_type:'single_choice', content:'选择 $1+1$ 的结果。\n\n![题图](/static/test_uploads/diagram.png)', answer_markdown:'参考答案为 $2$。\n\n![答案图](/static/test_uploads/key.png)', image_paths:['/static/test_uploads/diagram.png','/static/test_uploads/key.png']},
    {id:89, seq_num:9, question_type:'detailed_answer', content:'原题：计算 $3+5$。', answer_markdown:'代入得 $8$。'},
].map(x => ({image_paths:[], answer_tikz_assets:[], difficulty:'medium', ...x}));
const saved = {id:17, title:'讲题测试', question_count:2, paper_type:'exam_19',
    questions:[{id:89, score:5, question:q[1], content_override:'本卷改写的题干 $3+5$。'}, {id:41, score:5, question:q[0]}]};
const browser = await chromium.launch({ ...(process.env.CHROMIUM_PATH ? {executablePath: process.env.CHROMIUM_PATH} : {}) });
try {
 const page = await browser.newPage({viewport:{width:1440,height:900}});
 page.setDefaultTimeout(8500);
 if (process.env.DEBUG_LESSON) {
   page.on('pageerror', e => console.error(e.message));
   page.on('console', m => { if(m.type()==='error') console.error(m.text()); });
   page.on('request', r => { if (r.url().includes('/api/')) console.error(r.method(), r.url()); });
 }
 await page.route('**/*', async route => {
   const url = new URL(route.request().url());
   if (url.origin !== 'http://mathbank.test') return route.abort();
   const asset = manifest.get(url.pathname.startsWith('/static/test_uploads/') ? '/static/favicon.png' : url.pathname);
   if (asset) return route.fulfill({contentType:asset.type, body:await readFile(asset.file)});
   if (url.pathname.startsWith('/api/')) {
     const body = url.pathname === '/api/questions' ? {items:q,total:2,total_pages:1,page:1} :
       q.find(x=>url.pathname==='/api/questions/'+x.id) ??
       (url.pathname === '/api/paper/questions' ? {status:'success', data:q} :
       url.pathname === '/api/papers' ? {status:'success',data:[saved]} :
       url.pathname === '/api/papers/17' ? {status:'success',data:saved} : {status:'success',data:[]});
     return route.fulfill({json:body});
   }
   return route.fulfill({status:404,body:''});
 });
 await page.goto('http://mathbank.test/');
 await page.click('#appNavBank');
 await page.click('#questionsList [data-id="41"]');
 await page.click('#studioFromBank');
 await page.waitForFunction(()=>studioDialog.open && !!studioStem.querySelector('.katex') && !studioPen.disabled);
 assert(await page.evaluate(()=>studioSolution.hidden && !studioAnswer.hasChildNodes() && studioNavigator.hidden));
 assert.equal(await page.locator('#studioStem img[src$="/diagram.png"]').count(),1);
 assert.equal(await page.locator('#studioStem img[src$="/key.png"], #studioStem [data-editor-figure-layout]').count(),0);
 const small=await page.locator('#studioStem').evaluate(el=>parseFloat(getComputedStyle(el).fontSize));
 await page.click('#studioFont');
 assert(await page.locator('#studioStem').evaluate(el=>parseFloat(getComputedStyle(el).fontSize))>small);
 await page.click('#studioPen');
 const box=await page.locator('#studioInkSheet').boundingBox();
 const x=box.x+100, y=box.y+100;
 await page.mouse.move(x,y);await page.mouse.down();await page.mouse.move(x+85,y,{steps:7});await page.mouse.up();
 const marks=()=>page.locator('#studioInkSheet > g > polyline').count();
 assert.equal(await marks(),1);
 await page.click('#studioInkUndo'); assert.equal(await marks(),0);
 await page.click('#studioInkRedo'); assert.equal(await marks(),1);
 await page.click('#studioEraser');
 await page.mouse.move(x+45,y-12);await page.mouse.down();await page.mouse.move(x+45,y+12,{steps:7});await page.mouse.up();
 assert(await page.locator('#studioInkSheet mask').count()>0);
 await page.click('#studioReveal'); assert(await page.locator('#studioAnswer .katex').count()>0);
 await page.click('#studioFullscreen');
 await page.waitForFunction(()=>document.fullscreenElement?.classList.contains('lesson-shell'));
 await page.click('#studioFullscreen'); await page.waitForFunction(()=>!document.fullscreenElement && studioDialog.open);
 assert.equal(await marks(),1); assert(await page.locator('#studioAnswer .katex').count()>0);
 await page.click('#studioClose'); assert(await page.evaluate(()=>!studioDialog.open && document.activeElement===studioFromBank));
 await page.click('#appNavRecords');
 await page.click('.saved-paper-lesson-action');
 await page.waitForFunction(()=>studioDialog.open && !studioReveal.disabled && !!studioStem.textContent);
 assert.deepEqual(await page.locator('#studioQuestionList button').allTextContents(),['1','15']);
 await page.click('#studioReveal'); await page.click('#studioNext');
 await page.waitForFunction(()=>studioStem.textContent.includes('本卷改写'));
 assert(await page.evaluate(()=>studioSolution.hidden && !studioAnswer.hasChildNodes()));
 await page.click('#studioClose');
 await page.click('.saved-paper-load-action');
 await page.click('#studioFromPaper');
 if (process.env.DEBUG_LESSON) console.error(await page.evaluate(()=>({workspace:PaperStore.activeWorkspace, meta:PaperStore.meta.title, cart:PaperStore.cart, keys:Object.keys(PaperStore.questionsMap), status:studioStatus.textContent, open:studioDialog.open})));
 await page.waitForFunction(()=>studioDialog.open && !studioReveal.disabled && !!studioStem.textContent);
 assert.deepEqual(await page.locator('#studioQuestionList button').allTextContents(),['1','15']);
 await page.click('#studioNext');
 await page.setViewportSize({width:375,height:760});
 await page.click('#studioReveal');
 const reading=await page.locator('#studioReading').boundingBox(), answer=await page.locator('#studioSolution').boundingBox();
 assert(reading && answer && answer.y>=reading.y+reading.height-1);
 await page.click('#studioClose');
 console.log('PASS: bank / saved paper / editing paper; printed numbering and override, answer concealment, math, ink/erase/undo/redo, fullscreen/focus, phone split layout');
} finally { await browser.close(); }
