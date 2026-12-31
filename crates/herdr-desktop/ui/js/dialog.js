// 确认和填写用的小弹窗。一次只有一个，Esc 等于取消。
import { $, element, esc, icon } from './lib/dom.js';

let notify = () => {};
/** 记下现在的焦点和光标，返回归还它们的函数。 */
function hold() {
  const el = document.activeElement;
  const at = el?.matches('textarea, input[type="text"]') ? [el.selectionStart, el.selectionEnd] : null;
  return () => {
    // close 事件来得晚，期间用户可能已经去了别处（比如正在改名），那时不抢焦点。
    const now = document.activeElement;
    if ((!now || now === document.body) && el?.isConnected) el.focus({ preventScroll: true });
    // 用鼠标点按钮关掉时，浏览器只还了焦点，光标还在别处，打字会没有反应。
    if (at && document.activeElement === el) el.setSelectionRange(...at);
  };
}

export const onDialogChange = (fn) => { notify = fn; };

/**
 * 返回 Promise：取消得到 null；确认得到 true，有输入框时得到文字。
 * danger 为真时默认停在“取消”上，回车不会误删。
 */
export function ask({ title, text = '', list = [], action, cancel = '取消', danger = false, input = null }) {
  $('#ask')?.remove();
  const giveBack = hold();
  const box = element(`<dialog class="modal" id="ask" aria-labelledby="askTitle"${text ? ' aria-describedby="askSay"' : ''}><form method="dialog">
    <h2 id="askTitle">${esc(title)}</h2>${text ? `<p id="askSay">${esc(text)}</p>` : ''}${list.length ? `<ul>${list.map((x) => `<li>${esc(x)}</li>`).join('')}</ul>` : ''}
    ${input ? `<label class="field"><span>${esc(input.label)}</span><input type="text" value="${esc(input.value || '')}" placeholder="${esc(input.placeholder || '')}" maxlength="${input.max || 120}" autocomplete="off" spellcheck="false"></label>` : ''}
    <div class="do"><button class="btn" type="button" value="no">${esc(cancel)}</button><button class="btn ${danger ? 'danger' : 'primary'}" type="submit" value="yes">${esc(action)}</button></div></form></dialog>`);
  document.body.append(box);
  const field = $('input', box), yes = $('[value=yes]', box);
  const check = () => { if (field && !input.optional) yes.disabled = !field.value.trim(); };
  check();
  return new Promise((done) => {
    let answer = null;
    field?.addEventListener('input', check);
    // 组字时的回车只上屏，不提交。
    field?.addEventListener('keydown', (e) => { if (e.key === 'Enter' && (e.isComposing || e.keyCode === 229)) e.preventDefault(); });
    $('[value=no]', box).addEventListener('click', () => box.close());
    $('form', box).addEventListener('submit', (e) => { e.preventDefault(); if (yes.disabled) return; answer = field ? field.value.trim() : true; box.close(); });
    box.addEventListener('click', (e) => { if (e.target === box) box.close(); });
    box.addEventListener('close', () => { box.remove(); notify(); giveBack(); done(answer); });
    box.showModal();
    (field || $(danger ? '[value=no]' : '[value=yes]', box)).focus();
    field?.select();
    notify();
  });
}
/**
 * 几项一起填的弹窗。submit(values, box) 返回错误说明就留在表单里，不返回就关掉。
 * 返回 {box, done}：done 在关掉后得到 true（提交成功）或 null。
 */
export function form({ title, text = '', html, action, busy = '请稍候', submit }) {
  let ok = null, finish;
  const done = new Promise((r) => { finish = r; });
  const box = sheet({
    title, cls: 'form', onClose: () => finish(ok),
    html: `<form method="dialog" novalidate>${text ? `<p>${esc(text)}</p>` : ''}${html}<p class="form-err" role="alert" hidden></p><div class="do"><button class="btn" type="button" value="no">取消</button><button class="btn primary" type="submit" value="yes">${esc(action)}</button></div></form>`,
  });
  const el = $('form', box), yes = $('[value=yes]', box), err = $('.form-err', box);
  const say = (message) => { err.textContent = message || ''; err.hidden = !message; };
  el.addEventListener('keydown', (e) => { if (e.key === 'Enter' && (e.isComposing || e.keyCode === 229)) e.preventDefault(); });
  el.addEventListener('input', () => say(''));
  $('[value=no]', box).addEventListener('click', () => box.close());
  el.addEventListener('submit', async (e) => {
    e.preventDefault();
    if (yes.disabled) return;
    say('');
    yes.disabled = true;
    yes.textContent = busy;
    const problem = await submit(Object.fromEntries(new FormData(el)), box);
    if (!problem) { ok = true; box.close(); return; }
    yes.disabled = false;
    yes.textContent = action;
    say(problem);
  });
  return { box, done };
}

/** 只看不填的弹窗，html 由调用方拼好并转义。 */
export function sheet({ title, html, cls = '', onClose }) {
  $('#ask')?.remove();
  const giveBack = hold();
  const box = element(`<dialog class="modal sheet ${cls}" id="ask" aria-labelledby="askTitle"><header><h2 id="askTitle">${esc(title)}</h2><button class="icon-btn" aria-label="关闭" title="关闭">${icon('x')}</button></header>${html}</dialog>`);
  document.body.append(box);
  $('header button', box).addEventListener('click', () => box.close());
  box.addEventListener('click', (e) => { if (e.target === box) box.close(); });
  box.addEventListener('close', () => { box.remove(); notify(); giveBack(); onClose?.(); });
  box.showModal();
  notify();
  return box;
}
export const dialogOpen = () => Boolean($('#ask')?.open);
