// 通用的 DOM 小工具。这里的函数不知道任何业务数据。
export const $ = (selector, root = document) => root.querySelector(selector);

const ENTITY = { '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' };
/** 所有拼进 HTML 的外部文字都要先经过它。 */
export const esc = (value) => String(value ?? '').replace(/[&<>"']/g, (c) => ENTITY[c]);

export const icon = (name, cls = '') => `<svg class="ic ${cls}" aria-hidden="true"><use href="#i-${name}"/></svg>`;
export const chevron = icon('chev', 'chev');

const STATUS = {
  idle: '<circle cx="7" cy="7" r="4.6"/>',
  running: '<path d="M7 1.8A5.2 5.2 0 1 1 1.8 7"/>',
  waiting: '<circle cx="7" cy="7" r="6.6"/><path d="M7 3.8v3.6M7 10.1v.01"/>',
  done: '<circle cx="7" cy="7" r="5.6" stroke-width="1.3"/><path d="M4.6 7.2l1.7 1.7 3.2-3.6"/>',
};
export const STATUS_WORD = { idle: '空闲', running: '运行中', waiting: '等待确认', done: '已完成' };
export const statusIcon = (state) => `<svg class="st ${state}" viewBox="0 0 14 14" aria-hidden="true">${STATUS[state] || STATUS.idle}</svg>`;

/** 把一段只有一个根节点的 HTML 变成元素。只用于本应用自己拼的 HTML。 */
export function element(html) {
  const t = document.createElement('template');
  t.innerHTML = html.trim();
  return t.content.firstElementChild;
}

/**
 * 按行更新列表：rows 是每行一个元素的 HTML，只换变了的行，其余元素原样留着。
 * 长列表里一行变化时，不用重建整个列表。
 */
export function putRows(host, rows) {
  const prev = host.shownRows || [];
  if (!host.shownRows) host.replaceChildren();
  let head = 0;
  while (head < prev.length && head < rows.length && prev[head] === rows[head]) head++;
  let tail = 0;
  while (tail < prev.length - head && tail < rows.length - head && prev[prev.length - 1 - tail] === rows[rows.length - 1 - tail]) tail++;
  host.shownRows = rows;
  if (head === prev.length && head === rows.length) return;
  const nodes = [...host.children];
  // 中间这段里内容相同的行直接挪过去用。
  const spare = new Map();
  for (let i = head; i < prev.length - tail; i++) { const same = spare.get(prev[i]); if (same) same.push(nodes[i]); else spare.set(prev[i], [nodes[i]]); }
  let at = nodes[head] || null;
  const end = nodes[prev.length - tail] || null;
  for (let i = head; i < rows.length - tail; i++) {
    const node = spare.get(rows[i])?.shift() || element(rows[i]);
    if (node === at) at = at.nextSibling; else host.insertBefore(node, at);
  }
  while (at && at !== end) { const next = at.nextSibling; at.remove(); at = next; }
}

/** 一帧里来多少次都只做最后一次。返回的函数带 flush()：马上做掉还没做的。 */
export function perFrame(fn) {
  let frame = 0, last = null;
  const run = () => { frame = 0; const args = last; last = null; fn(...args); };
  const later = (...args) => { last = args; frame ||= requestAnimationFrame(run); };
  later.flush = () => { if (frame) { cancelAnimationFrame(frame); run(); } };
  later.cancel = () => { cancelAnimationFrame(frame); frame = 0; last = null; };
  return later;
}

export const nextFrame = () => new Promise((done) => requestAnimationFrame(done));

export function debounce(fn, ms) {
  let timer = 0;
  return (...args) => { clearTimeout(timer); timer = setTimeout(() => fn(...args), ms); };
}

let toastTimer = 0;
/** action：{label, run}，提示里带一个按钮；鼠标或焦点停在上面时先不收。 */
export function toast(text, ms = 2200, action) {
  const el = $('#toast');
  el.textContent = text;
  if (action) {
    const button = element(`<button class="link">${esc(action.label)}</button>`);
    button.addEventListener('click', () => action.run());
    el.append(button);
  }
  el.classList.add('on');
  const hide = () => {
    if (action && el.matches(':hover, :focus-within')) { toastTimer = setTimeout(hide, 1000); return; }
    el.classList.remove('on');
    $('.link', el)?.remove();
  };
  clearTimeout(toastTimer);
  toastTimer = setTimeout(hide, ms);
}

let keyed = false; // 上一次操作是不是键盘
addEventListener('keydown', () => { keyed = true; }, true);
addEventListener('pointerdown', () => { keyed = false; }, true);
/** 行里的小按钮平时不显示，聚焦不了：先给这一行加 .at 让它显示。不靠 :focus-within，窗口不在前台时它不成立。 */
export function focusOn(el, options) {
  el?.closest('.acts')?.closest('.item-row')?.classList.add('at');
  el?.focus(options);
}
addEventListener('focusout', (e) => {
  const row = e.target.closest?.('.item-row.at');
  // 只是窗口退到后台时，焦点其实还在原处。
  if (row && e.target !== document.activeElement && !row.contains(e.relatedTarget)) row.classList.remove('at');
});

/** 那一行没了，把焦点交给别处：键盘操作时才画焦点框，鼠标点的不画。 */
export const passFocus = (el) => el?.focus({ preventScroll: true, focusVisible: keyed });
