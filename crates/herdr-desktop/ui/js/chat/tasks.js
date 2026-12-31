// 后台任务和子任务：输入框上方的一行，点开看列表。只显示来源明确报告的。
import { esc, icon, statusIcon } from '../lib/dom.js';
import { seconds } from '../lib/format.js';

const KIND = { command: ['后台命令', 'term'], agent: ['子任务', 'branch'], other: ['任务', 'run'] };
const WORD = { running: '运行中', done: '已完成', failed: '失败', stopped: '已停止', unknown: '状态不明' };

const spent = (t) => {
  if (!t.since) return '';
  if (t.state === 'running') return `<span class="n" data-since="${Number(t.since)}">${seconds((Date.now() - t.since) / 1000)}</span>`;
  return t.endedAt ? `<span class="n">${seconds((t.endedAt - t.since) / 1000)}</span>` : '';
};

export function tasksHtml(list, open) {
  if (!list.length) return '';
  const count = (state) => list.filter((t) => t.state === state).length;
  const running = count('running'), failed = count('failed');
  const say = [running ? `${running} 项任务正在运行` : `${list.length} 项任务`, failed && `${failed} 项失败`, !running && !failed && list.every((t) => t.state === 'done') && '都完成了'].filter(Boolean).join('，');
  return `<section class="tasks" aria-label="后台任务"><button class="tasks-head" data-do="tasks" data-key="tasks" aria-expanded="${open}">${running ? statusIcon('running') : icon(failed ? 'x' : 'check')}<span class="cut">${say}</span>${icon('chev', 'chev')}</button>${open ? `<ul>${list.map((t) => {
    const [kind, glyph] = KIND[t.kind] || KIND.other;
    return `<li>${icon(glyph)}<span class="sr">${kind}</span><span class="lbl"><span class="cut" title="${esc(t.title)}">${esc(t.title)}</span>${t.note ? `<small class="cut">${esc(t.note)}</small>` : ''}</span>${spent(t)}<span class="n${t.state === 'failed' ? ' c-fail' : t.state === 'running' ? ' c-running' : ''}">${WORD[t.state] || WORD.unknown}</span>${t.sessionId ? `<button class="link" data-do="open" data-id="${esc(t.sessionId)}" data-key="${esc(`task-${t.id}`)}">查看</button>` : ''}</li>`;
  }).join('')}</ul>` : ''}</section>`;
}

/** 每秒只改数字，不重画。 */
export function tickTasks(box) {
  for (const n of box.querySelectorAll('[data-since]')) n.textContent = seconds((Date.now() - n.dataset.since) / 1000);
}
