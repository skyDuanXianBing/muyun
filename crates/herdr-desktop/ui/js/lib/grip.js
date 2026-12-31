// 拖动边界调大小：鼠标、键盘、双击恢复。左右两边和左栏中间的横线共用，只管流程，大小怎么算由调用方决定。

import { perFrame } from './dom.js';

const STEP = 24;

/**
 * size() 现在多大；axis 是左右拖(x)还是上下拖(y)；toward 是往右、往下拖时变大(1)还是变小(-1)；
 * set(px) 改大小，一帧最多一次；reset() 恢复默认；done() 改完了，保存。
 */
export function bindGrip(grip, { win, size, toward, axis = 'x', set, reset, done }) {
  const at = (e) => (axis === 'y' ? e.clientY : e.clientX);
  const keys = axis === 'y' ? { ArrowUp: -STEP, ArrowDown: STEP } : { ArrowLeft: -STEP, ArrowRight: STEP };
  const marks = axis === 'y' ? ['dragging', 'dragging-y'] : ['dragging'];
  grip.addEventListener('pointerdown', (e) => {
    if (e.button || win.classList.contains('dragging')) return;
    e.preventDefault();
    grip.setPointerCapture(e.pointerId);
    grip.classList.add('on');
    win.classList.add(...marks);
    const from = size() - toward * at(e);
    let x = at(e), moved = false;
    const apply = perFrame((next) => {
      if (next === x) return;
      x = next;
      moved = true;
      set(from + toward * x);
    });
    const move = (ev) => { if (ev.pointerId === e.pointerId) apply(at(ev)); };
    const stop = (ev) => {
      if (ev && ev.pointerId !== e.pointerId) return;
      if (ev?.type === 'pointerup') apply(at(ev));
      apply.flush();
      for (const name of ends) grip.removeEventListener(name, stop);
      grip.removeEventListener('pointermove', move);
      window.removeEventListener('blur', cancel);
      win.removeEventListener('gripcancel', cancel);
      if (grip.hasPointerCapture(e.pointerId)) grip.releasePointerCapture(e.pointerId);
      grip.classList.remove('on');
      win.classList.remove(...marks);
      // 即使最后一帧尺寸没变，也要通知原生终端按最终宽度重排。
      win.dispatchEvent(new Event('gripend'));
      if (moved) done(); // 只点一下不算改过
    };
    const cancel = () => stop();
    window.addEventListener('blur', cancel);
    win.addEventListener('gripcancel', cancel);
    grip.addEventListener('pointermove', move);
    const ends = ['pointerup', 'pointercancel', 'lostpointercapture'];
    for (const name of ends) grip.addEventListener(name, stop);
  });
  grip.addEventListener('keydown', (e) => {
    const by = keys[e.key];
    if (!by || e.metaKey || e.ctrlKey || e.altKey) return;
    e.preventDefault();
    set(size() + toward * by);
    done();
  });
  grip.addEventListener('dblclick', () => { reset(); done(); });
}
