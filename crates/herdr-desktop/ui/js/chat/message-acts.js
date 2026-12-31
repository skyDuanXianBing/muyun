// 消息下面的一排操作：复制、改一改重发、重新生成、从这里分出新会话。
// 它在忙时后三项只藏起来、不拆掉（见 .rows.busy），旧消息的内容不跟着状态变。
// 后三项要来源给了位置（point）并且声明支持才出现；这里不会用“再发一遍”来代替。
import { element, icon } from '../lib/dom.js';

const ACT = {
  copy: ['复制', 'copy'], edit: ['修改后重发', 'edit'], regenerate: ['重新生成', 'reload'], fork: ['从这里分出新会话', 'branch'],
};

/** 第 i 条所在的这一轮回复：连着的几条助手消息算一轮，操作只放在最后一条下面。 */
function turnAt(messages, i) {
  let from = i;
  while (from > 0 && messages[from - 1].role !== 'user') from--;
  return messages.slice(from, i + 1);
}

const textOf = (list) => list.flatMap((m) => m.blocks.map((b) => (b.type === 'text' ? b.md : b.type === 'plain' ? b.text : ''))).filter((t) => t.trim()).join('\n\n');

/** 返回 {copy: 文字, edit|regenerate|fork: 消息}；没有可做的返回 null。 */
export function actsOf(messages, i, { can, busy }) {
  const m = messages[i];
  const user = m.role === 'user';
  const last = messages[i + 1];
  if (m.local || m.state === 'streaming' || m.state === 'sending') return null;
  if (!user && ((last && last.role !== 'user') || (!last && busy))) return null;
  const turn = user ? [m] : turnAt(messages, i);
  const at = turn.findLast((x) => x.point !== undefined);
  const acts = {};
  const text = textOf(turn);
  if (text) acts.copy = text;
  if (at) {
    if (user && can('edit')) acts.edit = at;
    if (!user && can('regenerate')) acts.regenerate = at;
    if (can('fork')) acts.fork = at;
  }
  return Object.keys(acts).length ? acts : null;
}

/** 整排只占一个 Tab 停靠点，用 ← → 走。 */
export function placeActs(row, acts, last) {
  const names = acts ? Object.keys(acts).join(' ') : '';
  if ((row.acts?.dataset.names || '') !== names) {
    row.acts?.remove();
    row.acts = acts && element(`<div class="m-acts" role="toolbar" aria-label="这条消息" data-names="${names}">${Object.keys(acts).map((k, i) => `<button class="icon-btn" data-do="msg" data-id="${k}" aria-label="${ACT[k][0]}" title="${ACT[k][0]}" tabindex="${i ? -1 : 0}">${icon(ACT[k][1])}</button>`).join('')}</div>`);
    if (row.acts) row.append(row.acts);
  }
  row.acts?.classList.toggle('stay', last);
}

export function actsKey(e) {
  const bar = e.target.closest('.m-acts');
  const step = { ArrowRight: 1, ArrowLeft: -1 }[e.key];
  if (!bar || !step) return;
  const all = [...bar.children].filter((b) => b.checkVisibility({ visibilityProperty: true }));
  const next = all[all.indexOf(e.target) + step];
  if (!next) return;
  e.preventDefault();
  e.target.tabIndex = -1;
  next.tabIndex = 0;
  next.focus();
}
