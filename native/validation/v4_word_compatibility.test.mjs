import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import {test} from 'node:test';
import vm from 'node:vm';

const paper = readFileSync(new URL('../../static/js/paper.js', import.meta.url), 'utf8');
function setup(confirm, wordStatus = 200) {
    const requests = [];
    const saved = [];
    const question = {id:7, content:'原题', question_type:'detailed_answer'};
    const document = {body:{dataset:{workspace:'paper'}}, getElementById: () => null, addEventListener(){}};
    const window = {
        matchMedia: () => ({matches:false, addEventListener(){}}),
        addEventListener(){},
        __mathbankNativeOnly:true,
        confirm,
        MathBankClient: {desktop:true, save(blob, name) {saved.push({blob,name}); return true;}}
    };
    const fetch = async (path, request) => {
        requests.push({path, request});
        if (path.startsWith('/api/paper/questions?')) {
            return Response.json({status:'success',data:[question]});
        }
        if (path === '/api/runtime/pandoc/status') return Response.json({pandoc:{available:true}});
        if (path === '/api/paper/export/word') return Response.json({}, {status:wordStatus});
        throw new Error('Unexpected request: ' + path);
    };
    vm.runInNewContext(paper, {window, document, fetch, URLSearchParams, bindQuestionFilterPopover(){}, console});
    window.PaperStore.cart = [{id:7,score:8,content_override:'本卷专用题'}];
    window.PaperStore.questionsMap[7] = question;
    window.PaperStore.meta.answer_mode = 'answers_only';
    return {window, requests, saved};
}
function writes(requests) {
    return requests.filter(({request}) => request?.method === 'POST')
        .map(({request}) => JSON.parse(request.body));
}

test('native Word compatibility asks first and never probes/installs Pandoc or writes on decline', async () => {
    const {window, requests, saved} = setup(message => {
        assert.match(message, /正文仍可编辑/);
        assert.match(message, /公式将保留为图片/);
        return false;
    });
    await window.exportPaperWord('raster');
    assert.equal(writes(requests).length, 0);
    assert.equal(requests.some(({path}) => path.includes('/runtime/')), false);
    assert.equal(saved.length, 0);
});
test('explicit compatible Word download retains per-exam edits and teacher mode for only this request', async () => {
    const {window, requests, saved} = setup(() => true);
    await window.exportPaperWord('raster');
    await window.exportPaperWord();
    const [compatible, editable] = writes(requests);
    assert.equal(compatible.formula_mode, 'raster');
    assert.equal(editable.formula_mode, undefined);
    assert.equal(compatible.answer_mode, 'answers_only');
    assert.equal(compatible.questions[0].content_override, '本卷专用题');
    assert.equal(window.PaperStore.questionsMap[7].content, '原题');
    assert.equal(saved.length, 2);
});
test('editable Word failure does not automatically retry with rasterized formulas', async () => {
    const {window, requests, saved} = setup(() => {
        throw new Error('Must not automatically switch modes');
    }, 422);
    await window.exportPaperWord();
    assert.equal(writes(requests).length, 1);
    assert.equal(writes(requests)[0].formula_mode, undefined);
    assert.equal(saved.length, 0);
});
