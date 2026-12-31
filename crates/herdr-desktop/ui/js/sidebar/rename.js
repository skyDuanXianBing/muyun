// 就地改名：把那一行换成输入框。回车或点到别处保存，Esc 放弃。
import { $, esc } from '../lib/dom.js';

let now = null; // {kind, id, area, value, save}
let redraw = () => {};
const pending = new Map(); // 已提交、还没等到宿主更新的名字

export const initRename = (fn) => { redraw = fn; };
export const renaming = (kind, id, area) => now?.kind === kind && now.id === id && now.area === area;
/** 正在输入的那一块先不重画，免得打断输入。 */
export const held = (area) => Boolean(now?.drawn && now.area === area);
export const nameOf = (kind, id, name) => pending.get(`${kind}:${id}`) || name;
export const inputHtml = () => `<input class="rename" id="rename" type="text" value="${esc(now.value)}" maxlength="120" aria-label="新名字，留空恢复原名" placeholder="留空恢复原名" autocomplete="off" spellcheck="false">`;

/** save 收到去掉首尾空格的新名字；空文字表示恢复原名。找不到这一行时返回 false。 */
export function beginRename(kind, id, area, value, save) {
  finish(false);
  now = { kind, id, area, value, save };
  redraw();
  const input = $('#rename');
  if (!input) { now = null; redraw(); return false; }
  now.drawn = true;
  const mine = now;
  input.addEventListener('keydown', (e) => {
    if (e.isComposing || e.keyCode === 229) return;
    if (e.key !== 'Enter' && e.key !== 'Escape') return;
    e.preventDefault();
    e.stopPropagation();
    finish(e.key === 'Enter', true);
  });
  input.addEventListener('blur', () => { if (now === mine) finish(true); });
  input.focus();
  input.select();
  input.scrollIntoView({ block: 'nearest' });
  return true;
}

async function finish(commit, back) {
  if (!now) return;
  const { kind, id, area, value, save } = now;
  const text = $('#rename')?.value.trim() ?? value;
  const change = commit && text !== value;
  const key = `${kind}:${id}`;
  if (change && text) pending.set(key, text);
  now = null;
  redraw();
  if (back) document.querySelector(`[data-key="${{ tag: 't', proj: 'p' }[kind] || (area === 'agents' ? 'a' : 's')}-${CSS.escape(id)}"]`)?.focus();
  if (!change) return;
  const ok = await save(text);
  // 宿主的更新事件和答复谁先到不一定，稍等一下再撤掉，免得旧名字闪一下。
  setTimeout(() => { if (pending.get(key) === text) { pending.delete(key); redraw(); } }, ok ? 500 : 0);
}
