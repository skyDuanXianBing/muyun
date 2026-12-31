// 左栏各个动作共用：查能力、调宿主并说明失败原因。
import { call } from '../bridge/index.js';
import { explain } from '../errors.js';
import { esc, icon, toast } from '../lib/dom.js';
import { store } from '../store.js';

export const can = (name) => Boolean(store.capabilities[name]);
/** 能在这里结束的：正在运行、已有正式编号、还没在结束。 */
export const canEnd = (s) => Boolean(s.live && !s.provisional && !s.ending && can('sessionEnd'));
/** 会话行右边那个一点就收走的按钮；已归档的换成恢复。key 是 data-key 的前缀，text 为真时写字。 */
export function archiveButton(s, title, key, text = false) {
  if (!can('sessionMarks') || s.provisional || s.ending) return '';
  const [run, name, lead] = s.archived ? ['unarchive', '恢复', 'undo'] : ['archive', '归档', 'archive'];
  return `<button class="${text ? 'btn small' : 'icon-btn'} put" data-do="side-${run}" data-id="${esc(s.id)}" data-key="${key}${run}-${esc(s.id)}" aria-label="${name}：${esc(title)}" title="${name}"${text ? '' : ' tabindex="-1"'}>${icon(lead)}${text ? name : ''}</button>`;
}

/** 失败时说明原因；成功返回宿主的结果。 */
export async function run(method, params) {
  try { return await call(method, params) || {}; } catch (err) { toast(explain(err, 'side')); return null; }
}

/** 不在可选颜色里的就是“未分组”，对宿主来说是没有颜色。 */
export const plainTag = (id) => Boolean(store.palette && !store.palette.some((t) => t.id === id));
export const tagParam = (id) => (id && !plainTag(id) ? { tagId: id } : {});
/** 用户建的分组，不含“未分组”。 */
export const realTags = () => store.tags.filter((t) => !plainTag(t.id));

/** 新开的项目要等宿主更新列表后才看得到。 */
export function whenProject(id) {
  if (store.project(id)) return Promise.resolve(true);
  return new Promise((done) => {
    const off = store.onChange(() => { if (store.project(id)) stop(true); });
    const timer = setTimeout(() => stop(false), 5000);
    function stop(ok) { off(); clearTimeout(timer); done(ok); }
  });
}

/** 这些项目里正在运行的会话。 */
export const runningIn = (ids) => store.live.map((id) => store.session(id)).filter((s) => ids.includes(s.projectId));
