// 拖动边界调宽度：鼠标、键盘、双击恢复。左右两边共用，只管流程，宽度怎么算由调用方决定。

import { perFrame } from './dom.js';

const STEP = 24;

/**
 * size() 现在多宽；toward 是往右拖时变宽(1)还是变窄(-1)；
 * set(px) 改宽度，一帧最多一次；reset() 恢复默认；done() 改完了，保存。
 */
export function bindGrip(grip, { win, size, toward, set, reset, done }) {
  grip.addEventListener('pointerdown', (e) => {
    if (e.button || win.classList.contains('dragging')) return;
    e.preventDefault();
    grip.setPointerCapture(e.pointerId);
    grip.classList.add('on');
    win.classList.add('dragging');
    const from = size() - toward * e.clientX;
    let x = e.clientX, moved = false;
    const apply = perFrame((next) => {
      if (next === x) return;
      x = next;
      moved = true;
      set(from + toward * x);
    });
    const move = (ev) => { if (ev.pointerId === e.pointerId) apply(ev.clientX); };
    const stop = (ev) => {
      if (ev && ev.pointerId !== e.pointerId) return;
      if (ev?.type === 'pointerup') apply(ev.clientX);
      apply.flush();
      for (const name of ends) grip.removeEventListener(name, stop);
      grip.removeEventListener('pointermove', move);
      window.removeEventListener('blur', cancel);
      win.removeEventListener('gripcancel', cancel);
      if (grip.hasPointerCapture(e.pointerId)) grip.releasePointerCapture(e.pointerId);
      grip.classList.remove('on');
      win.classList.remove('dragging');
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
    const by = { ArrowLeft: -STEP, ArrowRight: STEP }[e.key];
    if (!by || e.metaKey || e.ctrlKey || e.altKey) return;
    e.preventDefault();
    set(size() + toward * by);
    done();
  });
  grip.addEventListener('dblclick', () => { reset(); done(); });
}
