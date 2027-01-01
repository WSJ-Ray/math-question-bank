// Real Chromium, shipped desktop assets and buttons, synthetic read-only API responses.
// Run: CHROMIUM_PATH=/path/to/chromium node native/validation/upstream_paper_browser.mjs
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
 page.setDefaultTimeout(8500);
 const errors = [];
 page.on('pageerror', error => { errors.push(error.message); console.error(error); });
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

 await page.click('#appNavRecords');
 await page.click('.saved-paper-load-action');
 await page.waitForSelector('.paper-q-item[data-qid="41"] .katex');
 const print = async mode => page.evaluate(async mode => {
    const messages=[];
    window.showToast = text => messages.push(text);
    let result=null;
    window.print=()=>{
       const root=document.getElementById('paperPrintOutput');
       result={pages:root.querySelectorAll('.paper-print-page').length,
               manual:root.querySelectorAll('.paper-print-new-page').length,
               stems:root.querySelectorAll('.paper-print-stem').length};
    };
    await window.printPaperLayout(mode);
    window.dispatchEvent(new Event('afterprint'));
    return result ?? messages;
 },mode);
 const countPages = () => page.locator('#a4PaperPreviewSheet .a4-paper-sheet').count();
 assert.equal(await countPages(),1);
 await page.evaluate(()=>{window.keptMath=document.querySelector('.paper-q-item[data-qid="89"] .katex');});
 await page.locator('[data-paper-break-after="41"]').click();
 await page.waitForSelector('[data-paper-manual-start] .paper-q-item[data-qid="89"]');
 assert.equal(await countPages(),2);
 assert.equal(await page.evaluate(()=>keptMath?.isConnected),true);
 assert.equal(await page.evaluate(()=>JSON.parse(localStorage.mathbank_paper_cart).find(q=>q.id===41).page_break_after),true);
 assert.deepEqual(await print('paper'),{pages:2,manual:0,stems:0});
 await page.evaluate(()=>PaperStore.meta.answer_mode='with_questions');
 assert.deepEqual(await print('answers'),{pages:0,manual:1,stems:2});
 await page.evaluate(()=>PaperStore.meta.answer_mode='answers_only');
 assert.deepEqual(await print('answers'),{pages:0,manual:0,stems:0});
 await page.evaluate(()=>window.updatePaperQuestionScore(89,'0'));
 assert.equal(await page.evaluate(()=>PaperStore.cart.find(x=>x.id===89).score),0);
 await page.locator('[data-paper-break-after="41"]').click();
 assert.equal(await countPages(),1);
 assert.equal(await page.evaluate(()=>PaperStore.cart.some(x=>x.page_break_after)),false);
 await page.evaluate(()=>window.removeFromCart(89));
 assert.equal(await page.locator('.a4-paper-sheet .paper-q-item').count(),1);
 await page.evaluate(()=>window.addToCart(89,0));
 assert.equal(await page.locator('.a4-paper-sheet .paper-q-item').count(),2);
 assert.equal(await page.evaluate(()=>PaperStore.cart.find(x=>x.id===89).score),0);
 assert.deepEqual(errors,[]);
 console.log('PASS: partial exam, page break, reuse, zero score, removal');
} finally { await browser.close(); }
