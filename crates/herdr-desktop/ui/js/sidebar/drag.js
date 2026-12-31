// 拖动项目：换先后，或拖到别的分组里；选中了几个就一起换分组。拖动分组：换先后。只算位置和画提示，真正移动由宿主完成。
import { element, esc, perFrame } from '../lib/dom.js';

const START = 5;
const EDGE = 28;
const SPEED = 0.5; // 靠边自动滚动，像素每毫秒

/**
 * can(): {order, tag, tags}，tags 表示分组能排先后；plain(tagId) 是不能动的“未分组”；many(id) 是和它一起选中的项目。
 * drop({kind, id, ids?, tagId, before}) 里 before 不传表示不改先后。
 */
export function initDrag(tree, { can, plain, many, name, hold, drop }) {
  let drag = null;

  /** 分组只能放在分组之间，“未分组”始终在最后。 */
  function tagSlot(y) {
    const rows = [...tree.querySelectorAll('.tag-row')];
    const tops = rows.map((n) => n.parentNode.getBoundingClientRect().top); // 标题会吸顶，要看整组的位置
    const real = rows.filter((n) => !plain(n.dataset.tag)).length;
    const at = Math.min(real - 1, Math.max(0, tops.findLastIndex((t) => t <= y)));
    const end = tops[at + 1] ?? tree.lastElementChild.getBoundingClientRect().bottom;
    if (y < (tops[at] + end) / 2) return { before: rows[at].dataset.tag, line: tops[at] };
    return { before: at + 1 < real ? rows[at + 1].dataset.tag : null, line: end };
  }

  function slot(y) {
    if (drag.kind === 'tag') return tagSlot(y);
    const { order, tag } = can();
    const heads = [...tree.querySelectorAll('.tag-row, .proj:not(.child)')];
    // 吸在顶上的标题盖着下面的行，指针在它上面就算是它。
    const title = heads.findIndex((h) => { if (!h.matches('.tag-row')) return false; const b = h.getBoundingClientRect(); return y >= b.top && y < b.bottom; });
    const at = title >= 0 ? title : Math.max(0, heads.findLastIndex((h) => h.getBoundingClientRect().top <= y));
    const head = heads[at];
    if (!head) return null;
    const next = heads[at + 1];
    const tagId = head.dataset.tag;
    if (drag.ids && !(drag.together && tagId === drag.tagId)) return tag ? { tagId, into: tagId } : null;
    if (tagId === drag.tagId ? !order : !tag) return null;
    const first = next?.matches('.proj') ? next : null;
    const r = head.getBoundingClientRect();
    if (!order) return { tagId, into: tagId };
    if (head.matches('.tag-row')) {
      if (!first) return { tagId, before: null, into: tagId };
      const top = first.getBoundingClientRect().top;
      return { tagId, before: first.dataset.id, ...(top < r.bottom - 1 ? { into: tagId } : { line: top }) }; // 第一行滚到标题下面了，线画不出来，改成点亮标题
    }
    if (y < r.top + r.height / 2) return { tagId, before: head.dataset.id, line: r.top };
    const end = first ? first.getBoundingClientRect().top : head.closest('.grp').getBoundingClientRect().bottom;
    return { tagId, before: first ? first.dataset.id : null, line: end };
  }

  const same = (s) => (drag.ids ? drag.ids.includes(s.before) : (drag.kind === 'tag' || s.tagId === drag.tagId) && (s.before === drag.id || s.before === drag.next));

  function draw() {
    const box = tree.getBoundingClientRect();
    const inside = drag.x > box.left && drag.x < box.right && drag.y > box.top - 20 && drag.y < box.bottom + 20;
    const found = inside ? slot(drag.y) : null;
    drag.to = found && !same(found) ? found : null;
    drag.ghost.style.transform = `translate(${drag.x + 10}px, ${drag.y + 6}px)`;
    drag.ghost.classList.toggle('no', !found);
    const show = drag.to?.line !== undefined;
    drag.line.hidden = !show;
    if (show) drag.line.style.transform = `translate(${box.left + 8}px, ${Math.min(box.bottom, Math.max(box.top, drag.to.line)) - 1}px)`;
    for (const row of tree.querySelectorAll('.tag-row')) row.classList.toggle('drop', row.dataset.tag === drag.to?.into);
  }

  function begin() {
    const peers = drag.kind === 'tag' ? [...tree.querySelectorAll('.tag-row')].map((n) => n.dataset.tag).filter((id) => !plain(id))
      : [...tree.querySelectorAll(`.proj:not(.child)[data-tag="${CSS.escape(drag.tagId)}"]`)].map((n) => n.dataset.id);
    drag.next = peers[peers.indexOf(drag.id) + 1] ?? null;
    const ids = drag.kind === 'tag' ? [] : many(drag.id);
    // 选中的都在同一个分组里，才能在这个分组里一起排先后。
    if (ids.length > 1) Object.assign(drag, { ids, together: ids.every((id) => peers.includes(id)) });
    drag.ghost = element(`<div class="drag-ghost" aria-hidden="true">${esc(drag.ids ? `${drag.ids.length} 个项目` : name(drag.kind, drag.id))}</div>`);
    drag.line = element('<div class="drag-line" aria-hidden="true" hidden></div>');
    drag.line.style.width = `${tree.clientWidth - 16}px`;
    document.body.append(drag.ghost, drag.line);
    drag.row.parentNode.classList.add('dragging');
    document.documentElement.classList.add('moving');
    hold(true);
    // 靠近上下边缘时自动滚动。
    let last = performance.now();
    const roll = (now) => {
      drag.timer = requestAnimationFrame(roll);
      const box = tree.getBoundingClientRect();
      const side = drag.y < box.top + EDGE ? -1 : drag.y > box.bottom - EDGE ? 1 : 0;
      if (side) { tree.scrollTop += side * Math.max(1, SPEED * Math.min(50, now - last)); draw(); }
      last = now;
    };
    drag.timer = requestAnimationFrame(roll);
  }
  const redraw = perFrame(draw); // 移动事件一帧可能来好几次

  function end(commit) {
    if (!drag) return;
    if (commit) redraw.flush(); else redraw.cancel();
    const { ghost, line, timer, kind, id, ids, tagId, to, row } = drag;
    drag = null;
    removeEventListener('pointermove', move);
    removeEventListener('pointerup', up);
    removeEventListener('pointercancel', cancel);
    removeEventListener('keydown', key, true);
    if (!ghost) return;
    cancelAnimationFrame(timer);
    ghost.remove();
    line.remove();
    document.documentElement.classList.remove('moving');
    row.parentNode?.classList.remove('dragging');
    tree.querySelector('.tag-row.drop')?.classList.remove('drop');
    // 松手时浏览器还会补一次点击，别把项目展开或收起。
    const swallow = (e) => { e.stopPropagation(); e.preventDefault(); };
    addEventListener('click', swallow, { capture: true, once: true });
    setTimeout(() => removeEventListener('click', swallow, { capture: true }), 0);
    hold(false);
    if (!commit || !to) return;
    if (kind === 'tag') drop({ kind, id, before: to.before });
    else if (ids) drop(to.before === undefined ? { kind, ids, tagId: to.tagId } : { kind, ids, before: to.before });
    else drop({ kind, id, tagId: to.tagId === tagId ? undefined : to.tagId, before: to.before });
  }

  const move = (e) => {
    drag.x = e.clientX;
    drag.y = e.clientY;
    if (!drag.ghost) { if (Math.hypot(e.clientX - drag.x0, e.clientY - drag.y0) < START) return; begin(); }
    redraw();
  };
  const up = () => end(true);
  const cancel = () => end(false);
  const key = (e) => { if (e.key === 'Escape' && drag?.ghost) { e.preventDefault(); e.stopPropagation(); end(false); } };

  tree.addEventListener('pointerdown', (e) => {
    const row = e.target.closest('.proj:not(.child) > .row, .tag-row > .row');
    const { order, tag, tags } = can();
    if (!row || e.button !== 0 || e.ctrlKey || e.metaKey || e.shiftKey || row.matches('.editing')) return;
    const { id, tag: tagId } = row.parentNode.dataset;
    const kind = row.parentNode.matches('.tag-row') ? 'tag' : 'proj';
    if (kind === 'tag' ? !tags || plain(id) : !order && !tag) return;
    drag = { kind, id, tagId, row, x0: e.clientX, y0: e.clientY };
    addEventListener('pointermove', move);
    addEventListener('pointerup', up);
    addEventListener('pointercancel', cancel);
    addEventListener('keydown', key, true);
  });
}
