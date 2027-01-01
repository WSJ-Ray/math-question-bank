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
const browser = await chromium.launch({chromiumSandbox:true, executablePath:process.env.CHROMIUM_PATH || undefined});
try {
 const page = await browser.newPage({viewport:{width:1440,height:900}});
 page.setDefaultTimeout(15000);
 let holdSecondQuestion;
 let heldRequestSeen = false;
 let rejectSecondQuestion = false;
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
   if (url.pathname==='/healthz') return route.fulfill({json:{status:'ready',ready:true}});
   if (url.pathname.startsWith('/api/')) {
     if (url.pathname.endsWith('/associated')) return route.fulfill({json:[]});
     if (url.pathname==='/api/config/sub-knowledge') return route.fulfill({json:{version_code:'A',sub_knowledge:[]}});
     if (url.pathname==='/api/config/metadata') return route.fulfill({json:{curriculum_version:'A'}});
     if (url.pathname==='/api/categories') return route.fulfill({json:{}});
     if (url.pathname==='/api/knowledge-points') return route.fulfill({json:{version_code:'A',items:[],total:0}});
     if (url.pathname === '/api/questions/89') {
       if (holdSecondQuestion) {
         const gate = holdSecondQuestion;
         heldRequestSeen = true;
         await gate;
       }
       if (rejectSecondQuestion) {
         rejectSecondQuestion = false;
         return route.fulfill({status:503,json:{detail:'Fixture read unavailable'}});
       }
     }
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
 // The bank selects the first result automatically. Wait for its detail
 // response instead of racing a second selection of the same question.
 await page.waitForFunction(()=>EditorState.questionId===41 && !editQuestionFromPreviewBtn.disabled
   && !!document.querySelector('#questionsList [data-id="41"].active'));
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
 await page.bringToFront();
 await page.click('#studioFullscreen');
 await page.waitForFunction(()=>document.fullscreenElement?.classList.contains('lesson-shell'));
 await page.click('#studioFullscreen'); await page.waitForFunction(()=>!document.fullscreenElement && studioDialog.open);
 assert.equal(await marks(),1); assert(await page.locator('#studioAnswer .katex').count()>0);
 await page.click('#studioClose'); assert(await page.evaluate(()=>!studioDialog.open && document.activeElement===studioFromBank));
 await page.click('#appNavRecords');
 await page.click('.saved-paper-lesson-action');
 await page.waitForFunction(()=>studioDialog.open && !studioReveal.disabled && !!studioStem.textContent);
 assert.deepEqual(await page.locator('#studioQuestionList button').allTextContents(),['1','15']);
 await page.click('#studioReveal');
 let releaseSecond;
 holdSecondQuestion = new Promise(resolve => { releaseSecond = resolve; });
 await page.click('#studioNext');
 try {
   for (let n=0; n<80 && !heldRequestSeen; n++) await new Promise(r=>setTimeout(r,25));
   assert(heldRequestSeen,'Expected a pending second-question request');
   assert(await page.evaluate(()=>studioStem.getAttribute('aria-busy')==='true'
        && studioSolution.hidden && !studioAnswer.hasChildNodes() && document.activeElement===studioReading));
   await page.keyboard.press('ArrowLeft');
   await page.waitForFunction(()=>studioAnnouncement.textContent==='第 1 题已就绪');
 } finally {
   holdSecondQuestion = null;
   releaseSecond();
 }
 assert(await page.evaluate(()=>studioStem.textContent.includes('选择') && !studioStem.textContent.includes('本卷改写')));
 rejectSecondQuestion = true;
 await page.click('#studioNext');
 await page.locator('#studioRetry').waitFor({state:'visible'});
 assert(await page.evaluate(()=>studioAnnouncement.textContent==='' && studioStem.getAttribute('aria-busy')==='false'
        && studioStatus.textContent==='未能读取这道题。' && !studioStem.hasChildNodes()));
 await page.click('#studioRetry');
 await page.waitForFunction(()=>studioAnnouncement.textContent==='第 15 题已就绪');
 assert(await page.evaluate(()=>studioRetry.hidden && studioStem.textContent.includes('本卷改写')
        && document.activeElement===studioReading));
 const lastNav=page.locator('#studioQuestionList button').last();
 await lastNav.focus();
 await page.keyboard.press('ArrowLeft');
 await page.waitForFunction(()=>studioAnnouncement.textContent==='第 1 题已就绪');
 assert(await page.evaluate(()=>document.activeElement===studioQuestionList.querySelector('[aria-current]')));
 await page.locator('.saved-paper-lesson-action').evaluate(el=>el.remove());
 await page.click('#studioClose');
 assert(await page.evaluate(()=>document.activeElement===appNavRecords));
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
 assert(await page.evaluate(()=>studioDialog.scrollWidth===studioDialog.clientWidth
        && studioReveal.getBoundingClientRect().bottom<=innerHeight));
 await page.click('#studioPen');
 assert(await page.evaluate(()=>!studioInkOptions.hidden && studioInkOptions.getAttribute('role')==='group'
        && studioInkOptions.getBoundingClientRect().right<=innerWidth
        && studioInkOptions.getBoundingClientRect().top>0));
 await page.locator('#studioInkOptions [data-pen-width]').first().focus();
 await page.keyboard.press('Escape');
 assert(await page.evaluate(()=>studioDialog.open && studioInkOptions.hidden && document.activeElement===studioPen));
 await page.click('#studioEraser');
 assert(await page.evaluate(()=>{
   const panel=studioEraserOptions.getBoundingClientRect(), trigger=studioEraser.getBoundingClientRect();
   return !studioEraserOptions.hidden && studioEraser.getAttribute('aria-expanded')==='true'
     && panel.left>=0 && panel.right<=innerWidth && panel.top>=0 && panel.bottom<trigger.top
     && Math.abs((panel.left+panel.right)-(trigger.left+trigger.right))<=2;
 }));
 await page.click('#studioClose');
 console.log('PASS: 3 entrances; math, ink, fullscreen; slow-load cancellation, retry, keyboard/focus, announcements, 375px panes and ink controls');
} finally { await browser.close(); }
