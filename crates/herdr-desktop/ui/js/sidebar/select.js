// 左栏多选：⌘ 点选、⇧ 连选。一次只选同一类，项目或会话。
import { $, esc, icon } from '../lib/dom.js';
import { store } from '../store.js';
import { can } from './host.js';

const state = { kind: null, ids: new Set(), last: null };
let redraw = () => {};

const allowed = (kind) => (kind === 'proj' ? can('projectBatch') || can('projectRemove') : kind === 'sess' && can('sessionBatch'));
export const isPicked = (kind, id) => state.kind === kind && state.ids.has(id);
export const pickedIds = () => [...state.ids];
export const pickedKind = () => (state.ids.size ? state.kind : null);

export function clearPicked() {
  if (!state.ids.size) return false;
  Object.assign(state, { kind: null, ids: new Set(), last: null });
  redraw();
  return true;
}

/** 已经不在的不再算选中。 */
export function prunePicked() {
  for (const id of state.ids) if (!(state.kind === 'proj' ? store.project(id) : store.session(id) && !store.session(id).hidden)) state.ids.delete(id);
  if (!state.ids.size) state.kind = null;
}

const rowsOf = (kind) => [...document.querySelectorAll(`#tree [data-menu=${kind}]`)].map((n) => n.dataset.id);

export function toggle(kind, id) {
  if (!allowed(kind)) return false;
  if (state.kind !== kind) Object.assign(state, { kind, ids: new Set() });
  if (state.ids.has(id)) state.ids.delete(id); else state.ids.add(id);
  state.last = id;
  redraw();
  return true;
}

/** 从上次点的那一行连选到这一行。 */
export function extend(kind, id) {
  if (!allowed(kind)) return false;
  if (state.kind !== kind || !state.last) return toggle(kind, id);
  const rows = rowsOf(kind);
  const [a, b] = [rows.indexOf(state.last), rows.indexOf(id)].sort((x, y) => x - y);
  if (a < 0) return toggle(kind, id);
  state.ids = new Set(rows.slice(a, b + 1));
  redraw();
  return true;
}

/** ⇧↑ ⇧↓：先选中现在这行，再连上下一行。 */
export function extendFrom(kind, from, to) {
  if (!allowed(kind)) return false;
  if (state.kind !== kind || !state.ids.has(from)) { Object.assign(state, { kind, ids: new Set([from]), last: from }); }
  return extend(kind, to);
}

export function initSelect(tree, fn) {
  redraw = fn;
  const rowAt = (e) => !e.target.closest('.acts, input') && e.target.closest('[data-menu=proj], [data-menu=sess]');
  tree.addEventListener('mousedown', (e) => { if (e.shiftKey && rowAt(e)) e.preventDefault(); }); // 不选中文字
  tree.addEventListener('click', (e) => {
    const row = rowAt(e);
    if (!e.metaKey && !e.shiftKey) { if (row) clearPicked(); return; }
    if (!row) return;
    if (!(e.shiftKey ? extend : toggle)(row.dataset.menu, row.dataset.id)) return;
    e.preventDefault();
    e.stopPropagation();
    $(`[data-key="${CSS.escape((row.dataset.menu === 'proj' ? 'p-' : 's-') + row.dataset.id)}"]`, tree)?.focus();
  }, true);
}

/** 选中以后左栏底部的操作条。 */
export function pickBar() {
  const n = state.ids.size;
  if (!n) return '';
  const act = (id, name, menu = false) => `<button class="link" data-do="${id}" data-key="${id}"${menu ? ' aria-haspopup="menu"' : ''}>${name}</button>`;
  const buttons = state.kind === 'proj'
    ? (can('projectBatch') ? act('pick-move', '移到分组', true) : '') + (can('projectRemove') ? act('pick-remove', '移走') : '')
    : act('pick-archive', '归档') + act('pick-more', '更多', true);
  return `<span role="status">已选 ${esc(n)} 个<span class="sr">${state.kind === 'proj' ? '项目' : '会话'}</span></span>${buttons}<button class="icon-btn" data-do="pick-clear" data-key="pick-clear" aria-label="取消选择" title="取消选择">${icon('x')}</button>`;
}
