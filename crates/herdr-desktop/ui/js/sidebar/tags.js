// 分组的增、删、换颜色、排先后。改名在 rename.js。
import { call } from '../bridge/index.js';
import { ask, form } from '../dialog.js';
import { explain } from '../errors.js';
import { esc, icon, toast } from '../lib/dom.js';
import { item } from '../menu.js';
import { store } from '../store.js';
import { plainTag, realTags, run } from './host.js';
import { revealTag, swapTag, tagDot } from './index.js';

export const MAX = () => store.palette?.length || 0;
export const freeColors = () => (store.palette || []).filter((c) => !store.tags.some((t) => t.id === c.id));

/** 建好后返回分组编号；取消返回 null。 */
export async function createTag() {
  const free = freeColors();
  if (!free.length) { await ask({ title: '分组已经用满', text: `每个分组占一种颜色，最多 ${MAX()} 个，现在都用上了。可以先删除不用的分组，里面的项目不会关闭。`, action: '知道了', cancel: '关闭' }); return null; }
  let made = null;
  const { box, done } = form({
    title: '新建分组', action: '新建', busy: '正在新建',
    html: `<label class="field"><span>名字</span><input name="name" type="text" maxlength="60" autocomplete="off" spellcheck="false" placeholder="例如 工作"></label>
      <fieldset class="field colors"><legend>颜色</legend>${free.map((c, i) => `<label title="${esc(c.name)}"><input type="radio" name="color" value="${esc(c.id)}" aria-label="${esc(c.name)}"${i ? '' : ' checked'}>${tagDot(c)}</label>`).join('')}</fieldset>`,
    async submit({ name, color }) {
      if (!name.trim()) return '请先起个名字。';
      try { await call('tag.create', { tagId: color, name: name.trim() }); made = color; return null; } catch (err) { return err.code === 'conflict' ? '这个颜色刚被用掉了，请换一个。' : explain(err, 'side'); }
    },
  });
  box.querySelector('[name=name]').focus();
  if (!await done) return null;
  revealTag(made);
  return made;
}

export function recolorMenu(id) {
  const free = freeColors();
  return free.length ? free.map((c) => item({ run: 'side-recolor', id, to: c.id, lead: tagDot(c), label: c.name })).join('') : '<div class="none">别的颜色都在用</div>';
}

export async function recolor(id, to) { if (await run('tag.recolor', { tagId: id, to })) swapTag(id, to); }

export async function deleteTag(id) {
  const tag = store.tags.find((t) => t.id === id);
  const n = store.projects.filter((p) => p.tagId === id).length;
  if (n && !await ask({ title: `删除分组“${tag.name}”？`, text: `里面的 ${n} 个项目会移到“未分组”，不会关闭，也不会删除文件。`, action: '删除分组', danger: true })) return;
  if (await run('tag.delete', { tagId: id, confirm: true })) toast(n ? `已删除，${n} 个项目在“未分组”里` : '已删除分组');
}

export async function moveTag(id, before) { return run('tag.move', { tagId: id, before }); }
export function stepTag(id, by) {
  const ids = realTags().map((t) => t.id);
  const at = ids.indexOf(id);
  return moveTag(id, by < 0 ? ids[at - 1] : ids[at + 2] ?? null);
}

/** 移到哪个分组。to 为空表示未分组；“新建分组”先建再移。 */
export function groupMenu(command, id, current) {
  const tags = realTags();
  return `${tags.map((t) => item({ run: command, id, to: t.id, lead: tagDot(t), label: t.name, checked: t.id === current })).join('')}${tags.length ? '<hr>' : ''}${item({ run: command, id, to: '', lead: '<i class="dot off"></i>', label: '未分组', checked: current !== undefined && plainTag(current) })}<hr>${item({ run: command, id, to: '+', lead: icon('plus'), label: '新建分组' })}`;
}
