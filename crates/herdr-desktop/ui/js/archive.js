// 归档和恢复。只是牧云里收起来，不动来源的会话文件。
// 正在运行的不能一点就收：先说明，由用户选“关闭并归档”。左栏、最近的会话、菜单和多选都走这里。
import { endSession } from './ending.js';
import { explain } from './errors.js';
import { toast } from './lib/dom.js';
import { canEnd } from './sidebar/host.js';
import { announce, dropNote } from './sidebar/notes.js';
import { store } from './store.js';

const SHOWN = 8; // 秒
let batch = { ids: [], until: 0, at: 'side' }; // 提示还在时接着归档，算在一起，一次撤销

/** changed(id)：它被关掉了，正在看它的那一页要跟着变。at：从哪边点的，side 或 page，提示就说在哪边。 */
export async function archive(ids, changed, at) {
  const list = ids.map((id) => store.session(id)).filter((s) => s && !s.provisional && !s.ending && !s.archived);
  if (list.length === 1 && list[0].live) { await closeFirst(list[0], changed, at); return; }
  const running = list.filter((s) => s.live).length;
  const rest = list.filter((s) => !s.live).map((s) => s.id);
  if (!rest.length) { if (running) toast('正在运行的会话要一个一个关闭并归档'); return; }
  await put(rest, at, running ? `，正在运行的 ${running} 个还在` : '');
}

async function closeFirst(s, changed, at) {
  if (!canEnd(s)) { toast('它还在运行，结束以后才能归档'); return; }
  if (await endSession(s.id, changed, { archive: true })) await put([s.id], at, '', s.title);
}

async function put(ids, at, more, closed) {
  try {
    const failed = await store.setArchived(ids, true);
    const done = ids.filter((id) => !failed.includes(id));
    if (failed.length) toast(`${failed.length} 个没有归档`);
    if (!done.length) return;
    batch = { ids: [...new Set([...(Date.now() < batch.until ? batch.ids : []), ...done])], until: Date.now() + SHOWN * 1000, at };
  } catch (err) {
    toast(closed ? `“${closed}”已经关闭，但没能归档` : explain(err, 'side'));
    return;
  }
  const n = batch.ids.length;
  const text = n > 1 ? `已归档 ${n} 个会话` : `${closed ? '已关闭并归档' : '已归档'}“${store.session(batch.ids[0]).title}”`;
  // 关掉的不会因为撤销又运行起来，话要说准。
  announce('archive', `${text}${more}`, { at, seconds: SHOWN, action: { label: closed && n === 1 ? '移回列表' : '撤销', run: undo } });
}

function undo() {
  const { ids, at } = batch;
  batch = { ids: [], until: 0, at };
  dropNote('archive');
  return unarchive(ids, at);
}

export async function unarchive(ids, at) {
  batch.ids = batch.ids.filter((id) => !ids.includes(id)); // 单独恢复过的，不再算进“撤销”
  try {
    const failed = await store.setArchived(ids, false);
    if (failed.length) toast(`${failed.length} 个没有恢复`);
    else announce('archive', ids.length > 1 ? `已恢复 ${ids.length} 个会话` : `已恢复“${store.session(ids[0]).title}”`, { at, seconds: 3 });
  } catch (err) { toast(explain(err, 'side')); }
}
