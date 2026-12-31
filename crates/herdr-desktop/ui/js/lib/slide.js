// 版面变化时的滑动。版面一次到位，只用 transform 把元素从旧位置滑到新位置，中间不重新排版。
const running = new Set();

/** 这些元素刚刚在版面里横移了 dx，让它们从原来的地方滑过来。 */
export function slide(elements, dx) {
  for (const a of running) a.cancel();
  running.clear();
  if (!dx || matchMedia('(prefers-reduced-motion: reduce)').matches) return;
  const css = getComputedStyle(document.documentElement);
  const timing = { duration: parseFloat(css.getPropertyValue('--t-base')) || 180, easing: css.getPropertyValue('--ease').trim() || 'ease-out' };
  for (const el of elements) {
    // 收起的一侧在版面里已经隐藏，滑出去之前仍要看得见。
    const a = el.animate([{ transform: `translateX(${-dx}px)`, visibility: 'visible' }, { transform: 'none', visibility: 'visible' }], timing);
    a.box = el;
    running.add(a);
    a.onfinish = () => running.delete(a);
  }
}

/** 元素停稳后的位置。原生视图要直接放到终点，不能照着滑动途中的位置摆。 */
export function restRect(el) {
  const { x, y, width, height } = el.getBoundingClientRect();
  let shift = 0;
  for (const a of running) if (a.box.contains(el)) shift += new DOMMatrixReadOnly(getComputedStyle(a.box).transform).e;
  return { x: x - shift, y, width, height };
}
