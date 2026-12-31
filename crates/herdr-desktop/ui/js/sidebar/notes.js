// 提示条，平时在左栏底部，也能放在“最近的会话”下面：能撤销的动作、克隆进度、找到的项目。每条有自己的编号，同编号的原地更新。
import { $, element, esc, icon, toast } from '../lib/dom.js';

const timers = new Map();
const find = (id) => $(`[data-note="${CSS.escape(id)}"]`);

/** host 是放在哪里，默认左栏底部。actions: [{label, run}]；percent 有值时显示进度；seconds 后自动收起，不给就一直留着。 */
export function note(id, { text, actions = [], percent, bad = false, seconds = 0, closable = true, host = $('#sideNotes') }) {
  let old = find(id);
  if (old && !host.contains(old)) { old.remove(); old = null; }
  const el = element(`<div class="side-note${bad ? ' bad' : ''}" data-note="${esc(id)}"><div class="say"><span>${esc(text)}</span>${closable ? `<button class="icon-btn" aria-label="收起提示" title="收起提示">${icon('x')}</button>` : ''}</div>${percent === undefined ? '' : `<div class="bar-line" role="progressbar" aria-label="${esc(text)}" aria-valuemin="0" aria-valuemax="100" aria-valuenow="${Math.round(percent)}"><i style="transform:scaleX(${Math.max(0, Math.min(100, percent)) / 100})"></i></div>`}${actions.length ? `<div class="do">${actions.map((a) => `<button class="link">${esc(a.label)}</button>`).join('')}</div>` : ''}</div>`);
  el.querySelectorAll('.do .link').forEach((b, i) => b.addEventListener('click', () => actions[i].run()));
  $('.say .icon-btn', el)?.addEventListener('click', () => dropNote(id));
  // 进度更新时别把焦点弄丢。
  const at = old ? [...old.querySelectorAll('button')].indexOf(document.activeElement) : -1;
  if (old) old.replaceWith(el); else host.append(el);
  if (at >= 0) el.querySelectorAll('button')[at]?.focus();
  clearTimeout(timers.get(id));
  timers.delete(id);
  if (seconds) timers.set(id, setTimeout(() => { if (!find(id)?.matches(':hover, :focus-within')) dropNote(id); }, seconds * 1000));
}

/** 从哪边点的就说在哪边：at 是 page 时说在“最近的会话”下面，其余说在左栏底部；那里看不见就说在窗口底部。action：{label, run}。 */
export function announce(id, text, { action, seconds = 8, at, ...rest } = {}) {
  const host = at === 'page' && $('#recentNotes');
  if (host) { note(id, { text, seconds, actions: action ? [action] : [], ...rest, host }); return; }
  // 收起有动画，动画途中它还算看得见，所以先看是不是已经要收起。
  if (!$('#win').classList.contains('no-side') && $('#sideNotes').checkVisibility({ visibilityProperty: true })) note(id, { text, seconds, actions: action ? [action] : [], ...rest });
  else { dropNote(id); toast(text, 8000, action); }
}

export function dropNote(id) {
  clearTimeout(timers.get(id));
  timers.delete(id);
  find(id)?.remove();
}
