import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';
import vm from 'node:vm';

const script = readFileSync(new URL('../../static/js/paper.js', import.meta.url), 'utf8');
function fixture() {
    const nodes = new Map(), saved = new Map();
    const node = id => {
        if (!nodes.has(id)) nodes.set(id, {
            textContent: '', value: '', maxLength: 500_000, validityMessage: '',
            addEventListener() {}, focus() {}, reportValidity() {}, showModal() { this.open = true; },
            close() { this.open = false; }, setCustomValidity(v) { this.validityMessage = v; },
            querySelector: s => node(id+s)
        });
        return nodes.get(id);
    };
    const doc = {
        addEventListener() {}, body: {dataset:{}}, getElementById: node,
        querySelector: () => null, querySelectorAll: () => []
    };
    const localStorage = {setItem: (k, v) => saved.set(k,v), getItem: k => saved.get(k) ?? null};
    const w = {matchMedia: () => ({matches:false, addEventListener(){}}), addEventListener(){}};
    vm.runInNewContext(script,{window:w, document:doc, localStorage, console, bindQuestionFilterPopover(){}});
    w.renderPaperCanvas = () => {};
    w.PaperStore.questionsMap[3] = {id:3, content:'Bank original', answer_markdown:'Teacher only'};
    w.PaperStore.cart.push({id:3,score:5,solution_space_lines:2});
    const edit = value => {
        w.editPaperQuestion(3,1);
        const field = node('paperQuestionContent');
        field.value = value;
        node('paperQuestionForm').onsubmit({preventDefault(){}});
        return field;
    };
    return {w, node, saved, edit};
}

test('edit/reset affects only the current paper and preserves line spacing', () => {
    const {w, node, saved, edit} = fixture();
    const source = w.PaperStore.questionsMap[3], item=w.PaperStore.cart[0];
    edit('Exam-specific stem');
    assert.equal(item.content_override,'Exam-specific stem');
    assert.equal(item.solution_space_lines,2);
    assert.equal(source.content,'Bank original');
    assert.equal(JSON.parse(saved.get('mathbank_paper_cart'))[0].content_override,'Exam-specific stem');
    assert.equal(node('paperQuestionDialog').open,false);
    w.editPaperQuestion(3,1);
    node('paperQuestionReset').onclick();
    assert.equal(node('paperQuestionContent').value,source.content);
    node('paperQuestionForm').onsubmit({preventDefault(){}});
    assert.ok(!('content_override' in item));
    assert.equal(source.answer_markdown,'Teacher only');
});

test('blank and overlong edits do not replace an accepted edit', () => {
    const {w, edit}=fixture();
    edit('A valid edit');
    for (const v of [' ', 'x'.repeat(500_001)]) {
        assert.ok(edit(v).validityMessage);
        assert.equal(w.PaperStore.cart[0].content_override,'A valid edit');
    }
});

test('answer layout preference is per browser; changing it does not write the cart', () => {
    const {w,saved}=fixture();
    assert.equal(w.PaperStore.meta.answer_mode,'with_questions');
    w.updatePaperMeta('answer_mode','answers_only');
    assert.equal(JSON.parse(saved.get('mathbank_paper_meta')).answer_mode,'answers_only');
    assert.equal(saved.has('mathbank_paper_cart'),false);
});
