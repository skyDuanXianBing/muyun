// 弹出菜单：同一时间只有一个，可带一层子菜单和搜索框。
// 方向键移动，→ 进子菜单，← 或 Esc 返回；关闭后焦点还给打开它的按钮。
import { $, esc, focusOn, icon } from './lib/dom.js';

let opener = null;
let expanded = null; // 打开前的 aria-expanded，关闭时还原
let subs = {};
let subOf = null;
let hover = 0;
let redraw = null; // 内容会变的菜单：重新取一遍主菜单的内容
let notify = () => {};

export const onMenuChange = (fn) => { notify = fn; };
export const menuOpener = () => opener;
export const menuOpen = () => !$('#pop').hidden;
/** 菜单占的位置，用来判断有没有盖住终端。 */
export const menuRects = () => ['#pop', '#sub'].map((s) => $(s)).filter((n) => !n.hidden).map((n) => n.getBoundingClientRect());
export const inMenu = (node) => Boolean(node.closest?.('#pop, #sub'));

/**
 * 一个菜单项。lead 是现成的 HTML（图标或色点），其余文字都会转义。
 * full：名字太长时换行，不截断。run 对应 data-do；sub 是子菜单的名字，两者选一个。
 */
export function item({ run, id, to, lead = '', label, note, checked, keys, danger, sub, disabled, full }) {
  const role = checked === undefined ? 'menuitem' : 'menuitemradio';
  return `<button class="row${note ? ' tall' : ''}${full ? ' full' : ''}${danger ? ' danger' : ''}" role="${role}"${checked === undefined ? '' : ` aria-checked="${Boolean(checked)}"`}${run ? ` data-do="${run}"` : ''}${id === undefined ? '' : ` data-id="${esc(id)}"`}${to === undefined ? '' : ` data-to="${esc(to)}"`}${sub ? ` data-sub="${sub}" aria-haspopup="menu" aria-expanded="false"` : ''}${disabled ? ' disabled' : ''}>${lead}<span class="lbl"><span class="cut">${esc(label)}</span>${note ? `<small>${esc(note)}</small>` : ''}</span>${checked ? icon('check', 'tick') : ''}${keys ? `<span class="kbd">${esc(keys)}</span>` : ''}${sub ? icon('chev', 'chev') : ''}</button>`;
}
export const cap = (text) => `<div class="cap" role="presentation">${esc(text)}</div>`;
export const rule = '<hr>';

const clamp = (v, max) => Math.max(8, Math.min(v, max));

/** at 是右键的位置；up 优先朝上；align 为 end 时右边对齐；search 是搜索框的提示文字。 */
export function openMenu(anchor, html, { up = false, at = null, align = 'start', search = '', label = '', role = 'menu', submenus = {}, wide = false, live = null } = {}) {
  const pop = $('#pop');
  const again = !at && opener === anchor && !pop.hidden;
  closeMenu();
  if (again) return;
  subs = submenus;
  redraw = live;
  pop.drawn = html;
  pop.innerHTML = `${search ? `<label class="find">${icon('search')}<input type="text" placeholder="${esc(search)}" aria-label="${esc(search)}" autocomplete="off" spellcheck="false"></label>` : ''}${html}${search ? '<div class="none" hidden>没有匹配的选项</div>' : ''}`;
  pop.setAttribute('role', role);
  pop.setAttribute('aria-label', label || anchor.getAttribute('aria-label') || anchor.textContent.trim());
  pop.hidden = false;
  pop.classList.toggle('wide', wide);
  opener = anchor;
  expanded = anchor.getAttribute('aria-expanded');
  if (!at) anchor.setAttribute('aria-expanded', 'true');
  anchor.closest('.proj, .item-row')?.classList.add('menu');
  const r = at ? { left: at.x, right: at.x, top: at.y, bottom: at.y - 4 } : anchor.getBoundingClientRect();
  pop.style.maxHeight = '';
  const h = pop.offsetHeight, w = pop.offsetWidth;
  pop.style.left = `${clamp(align === 'end' ? r.right - w : r.left, innerWidth - w - 8)}px`;
  const above = up || (r.bottom + h + 12 > innerHeight && (!at || r.top > h + 14));
  // 朝上时按底边定位，搜索后列表变短也贴着按钮。
  pop.style.top = above ? 'auto' : `${clamp(r.bottom + 6, innerHeight - h - 8)}px`;
  pop.style.bottom = above ? `${innerHeight - r.top + 6}px` : 'auto';
  if (above) pop.style.maxHeight = `min(60vh, ${Math.max(120, r.top - 14)}px)`;
  if (search) mark();
  const first = $('.find input', pop) || $('[aria-checked="true"]', pop) || $('button:not(:disabled)', pop);
  first?.focus({ focusVisible: false });
  first?.scrollIntoView({ block: 'nearest' });
  notify();
}

export function closeMenu(giveBack = false) {
  const pop = $('#pop');
  if (pop.hidden) return;
  closeSub();
  pop.hidden = true;
  redraw = null;
  document.querySelectorAll('.proj.menu, .item-row.menu').forEach((x) => x.classList.remove('menu'));
  const was = opener;
  opener = null;
  if (was) {
    if (expanded === null) was.removeAttribute('aria-expanded'); else was.setAttribute('aria-expanded', expanded);
    if (giveBack) focusOn(was.isConnected ? was : was.dataset.key && $(`[data-key="${CSS.escape(was.dataset.key)}"]`));
  }
  notify();
}

/** 菜单开着时内容变了：原地换掉，搜索的字、滚动位置和键盘停在哪一项都不动。标了 data-still 的（没读到、重试）不换，免得正要点时换成别的。 */
export function refreshMenu() {
  if (!menuOpen() || !redraw) return;
  const box = subOf ? $('#sub') : $('#pop');
  const html = subOf ? subs[subOf.dataset.sub]() : redraw();
  if (typeof html !== 'string' || html === box.drawn || $('[data-still]', box)) return;
  box.drawn = html;
  const at = box.contains(document.activeElement) && document.activeElement.closest('.row');
  const find = $('.find', box), top = box.scrollTop;
  for (const n of [...box.children]) if (n !== find) n.remove();
  box.insertAdjacentHTML('beforeend', `${html}${find ? '<div class="none" hidden>没有匹配的选项</div>' : ''}`);
  if (find) filter($('input', find).value);
  if (subOf) placeSub(subOf);
  box.scrollTop = top;
  if (at) ([...box.querySelectorAll('.row:not(:disabled)')].find((n) => n.dataset.id === at.dataset.id && n.dataset.do === at.dataset.do) || $('[aria-checked="true"]:not(:disabled)', box) || $('button:not(:disabled)', box))?.focus({ focusVisible: false, preventScroll: true });
  notify();
}

function openSub(button, focus) {
  clearTimeout(hover);
  if (subOf === button) { if (focus) $('#sub button')?.focus(); return; }
  closeSub();
  const sub = $('#sub');
  const made = subs[button.dataset.sub]();
  const ready = typeof made === 'string';
  sub.drawn = made;
  sub.innerHTML = ready ? made : '<div class="none" role="status">正在读取</div>';
  sub.setAttribute('aria-label', button.textContent.trim());
  sub.hidden = false;
  subOf = button;
  button.setAttribute('aria-expanded', 'true');
  placeSub(button);
  const enter = () => ($('[aria-checked="true"]', sub) || $('button:not(:disabled)', sub))?.focus();
  if (focus) enter();
  // 要现读的子菜单：读到时它还开着才换上内容。
  if (!ready) made.then((html) => {
    if (subOf !== button) return;
    sub.innerHTML = html;
    placeSub(button);
    if (focus) enter();
    notify();
  });
  notify();
}

function placeSub(button) {
  const sub = $('#sub');
  const r = button.getBoundingClientRect(), box = $('#pop').getBoundingClientRect();
  const w = sub.offsetWidth, h = sub.offsetHeight;
  const right = box.right + 2 + w < innerWidth - 8;
  sub.style.left = `${right ? box.right + 2 : clamp(box.left - w - 2, innerWidth - w - 8)}px`;
  sub.style.top = `${clamp(r.top - 6, innerHeight - h - 8)}px`;
}

function closeSub(giveBack = false) {
  clearTimeout(hover);
  if (!subOf) return false;
  const was = subOf;
  subOf = null;
  $('#sub').hidden = true;
  was.setAttribute('aria-expanded', 'false');
  if (giveBack) was.focus();
  notify();
  return true;
}

function filter(query) {
  const pop = $('#pop');
  const words = query.toLowerCase().split(/\s+/).filter(Boolean);
  let any = false, head = null;
  for (const n of pop.children) {
    if (n.matches('.cap')) { n.hidden = true; head = n; } else if (n.matches('hr')) { n.hidden = words.length > 0; head = null; } else if (n.matches('.row')) {
      const text = n.textContent.toLowerCase();
      const hit = words.every((w) => text.includes(w));
      n.hidden = !hit;
      if (hit) { any = true; if (head) head.hidden = false; }
    }
  }
  $('.none', pop).hidden = any;
  mark();
}

/** 标出按回车会选中的那一项。 */
function mark() {
  const rows = [...$('#pop').querySelectorAll('.row')];
  const first = rows.find((n) => !n.hidden && !n.disabled);
  for (const n of rows) n.classList.toggle('next', n === first);
}

export function initMenu() {
  const pop = $('#pop');
  pop.addEventListener('input', (e) => { if (e.target.closest('.find')) filter(e.target.value); });
  pop.addEventListener('click', (e) => { const b = e.target.closest('[data-sub]'); if (b) openSub(b, e.detail === 0); });
  pop.addEventListener('pointermove', (e) => {
    const b = e.target.closest('button');
    if (!b || b === subOf) { clearTimeout(hover); return; }
    clearTimeout(hover);
    hover = setTimeout(() => { if (b.dataset.sub) openSub(b); else closeSub(); }, 120);
  });
  $('#sub').addEventListener('pointerenter', () => clearTimeout(hover));
}

export function menuKeys(e) {
  if (!menuOpen()) return false;
  const inSub = $('#sub').contains(document.activeElement);
  const box = inSub ? $('#sub') : $('#pop');
  const find = $('.find input', $('#pop'));
  const typing = document.activeElement === find;
  const at = document.activeElement;
  if (e.key === 'Escape') { if (!inSub || !closeSub(true)) closeMenu(true); return true; }
  if (e.key === 'Tab') { e.preventDefault(); closeMenu(true); return true; }
  if (e.key === 'ArrowLeft' && inSub) { e.preventDefault(); closeSub(true); return true; }
  if (e.key === 'ArrowRight' && at?.dataset?.sub) { e.preventDefault(); openSub(at, true); return true; }
  const list = [...box.querySelectorAll('button:not(:disabled)')].filter((b) => b.checkVisibility());
  if (e.key === 'Enter' && typing) { e.preventDefault(); list[0]?.click(); return true; }
  const step = { ArrowDown: 1, ArrowUp: -1 }[e.key];
  if (step || ((e.key === 'Home' || e.key === 'End') && !typing)) {
    e.preventDefault();
    const i = list.indexOf(at);
    const next = e.key === 'Home' ? 0 : e.key === 'End' ? list.length - 1 : i < 0 ? (step > 0 ? 0 : list.length - 1) : i + step;
    if (find && !inSub && (next < 0)) find.focus(); else list[(next + list.length) % list.length]?.focus();
    return true;
  }
  // 焦点在选项上时继续打字，接着搜索。
  if (find && !typing && !inSub && e.key.length === 1 && e.key !== ' ' && !e.metaKey && !e.ctrlKey && !e.altKey) find.focus();
  return false;
}
