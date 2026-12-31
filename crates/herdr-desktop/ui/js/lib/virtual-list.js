// 变高虚拟列表：只把可见范围附近的行放进 DOM。
//
// 做法：上下各一个占位块，中间是连续的行。行高先估算，放进 DOM 后立刻量准。
// 任何高度变化都以“可视区里第一条还看得见的行”为锚点修正滚动位置，所以向上翻
// 历史、图片加载、流式追加都不会让正在看的内容移动。停在底部时改为跟随底部。
const OVERSCAN = 700;
const STICK = 32;

export class VirtualList {
  /**
   * @param {HTMLElement} scroller 滚动容器
   * @param {HTMLElement} host 行的父元素
   * @param {{key:(item)=>string, estimate:(item)=>number,
   *          render:(item, prev)=>HTMLElement, update:(el, item, prev)=>void, onRange?:()=>void}} options
   */
  constructor(scroller, host, options) {
    Object.assign(this, { scroller, host, options });
    this.items = [];
    this.tops = [0];
    this.index = new Map();
    this.heights = new Map();
    this.rows = new Map();
    this.stick = true;
    this.first = 0;
    this.last = 0;
    this.width = 0;
    this.lastTop = 0;
    this.above = document.createElement('div');
    this.below = document.createElement('div');
    host.replaceChildren(this.above, this.below);

    this.onScroll = () => {
      // 只有往上走才算离开底部。自动滚动的事件晚到时内容可能又变高了，那不是用户翻的。
      const { scrollTop } = this.scroller;
      if (this.distanceToEnd() < STICK) this.stick = true;
      else if (scrollTop < this.lastTop - 1) this.stick = false;
      this.lastTop = scrollTop;
      this.schedule();
    };
    // 往上拨一点就停止跟随，不等滚出阈值，否则流式输出时会被拽回去。
    this.onWheel = (e) => { if (e.deltaY < 0) this.stick = false; };
    scroller.addEventListener('scroll', this.onScroll, { passive: true });
    scroller.addEventListener('wheel', this.onWheel, { passive: true });
    this.observer = new ResizeObserver((entries) => this.onResize(entries));
    this.observer.observe(scroller);
  }

  destroy() {
    this.observer.disconnect();
    cancelAnimationFrame(this.frame);
    this.scroller.removeEventListener('scroll', this.onScroll);
    this.scroller.removeEventListener('wheel', this.onWheel);
  }

  distanceToEnd() {
    const s = this.scroller;
    return s.scrollHeight - s.scrollTop - s.clientHeight;
  }

  heightOf(item) {
    return this.heights.get(this.options.key(item)) ?? this.options.estimate(item);
  }

  /** 行有增减。 */
  rebuild() {
    this.index.clear();
    this.items.forEach((item, i) => this.index.set(this.options.key(item), i));
    this.tops = [0];
    this.stack(0);
  }

  /** 从第 from 行起重算每行的上沿。前面的行没变就不用动，流式追加时只算最后几行。 */
  stack(from) {
    const { items, tops } = this;
    tops.length = items.length + 1;
    for (let i = from; i < items.length; i++) tops[i + 1] = tops[i] + this.heightOf(items[i]);
  }

  /** 第一条底边在 y 以下的行。 */
  find(y) {
    let lo = 0, hi = this.items.length;
    while (lo < hi) {
      const mid = (lo + hi) >> 1;
      if (this.tops[mid + 1] <= y) lo = mid + 1; else hi = mid;
    }
    return lo;
  }

  /** 列表内容相对滚动容器的偏移（列表上方可能有“读取更早”的提示行）。 */
  origin() {
    return this.above.getBoundingClientRect().top - this.scroller.getBoundingClientRect().top + this.scroller.scrollTop;
  }

  anchor() {
    if (!this.items.length) return null;
    const y = this.scroller.scrollTop - this.origin();
    const i = Math.min(this.find(y), this.items.length - 1);
    return { key: this.options.key(this.items[i]), offset: y - this.tops[i] };
  }

  restore(anchor) {
    if (this.stick) {
      const end = this.scroller.scrollHeight - this.scroller.clientHeight;
      if (Math.abs(this.scroller.scrollTop - end) > 0.5) this.scroller.scrollTop = end;
      this.lastTop = this.scroller.scrollTop;
      return;
    }
    const i = anchor && this.index.get(anchor.key);
    if (i === undefined || i === null) return;
    const want = this.origin() + this.tops[i] + anchor.offset;
    if (Math.abs(this.scroller.scrollTop - want) > 0.5) this.scroller.scrollTop = want;
  }

  /** 换成另一份数据；anchor 是之前用 anchor() 存下的位置，不给就到底部。 */
  reset(items, anchor = null) {
    this.items = items;
    this.stick = !anchor;
    this.heights.clear();
    for (const el of this.rows.values()) el.remove();
    this.rows.clear();
    this.rebuild();
    // 先挂载可见行，避免首屏同步解析屏幕外的代码和图片。首次
    // ResizeObserver 回调会在量好行高后用正常预留范围补齐。
    this.layout(anchor, 0);
  }

  /** 数据数组在 fn 里被增删；位置保持不动。 */
  mutate(fn) {
    const anchor = this.anchor();
    fn();
    this.rebuild();
    // 还在显示的行可能换了内容，或者前面换了邻居（影响行距）。
    for (const [key, el] of this.rows) {
      const i = this.index.get(key);
      if (i !== undefined) this.options.update(el, this.items[i], this.items[i - 1]);
    }
    this.measure([...this.rows.keys()].filter((key) => this.index.has(key)));
    this.layout(anchor);
  }

  /** 行内容已被就地修改（流式追加），量一次高度并保持位置。 */
  touched(key) {
    if (!this.rows.has(key)) return;
    const anchor = this.anchor();
    if (this.measure([key])) this.layout(anchor); else this.restore(anchor);
  }

  row(key) { return this.rows.get(key); }

  measure(keys) {
    let from = Infinity;
    for (const key of keys) {
      const el = this.rows.get(key);
      const h = el?.getBoundingClientRect().height;
      if (h && Math.abs((this.heights.get(key) ?? -1) - h) > 0.25) { this.heights.set(key, h); from = Math.min(from, this.index.get(key) ?? 0); }
    }
    if (from === Infinity) return false;
    this.stack(from);
    return true;
  }

  schedule() {
    if (this.frame) return;
    this.frame = requestAnimationFrame(() => {
      this.frame = 0;
      const anchor = this.anchor();
      // 只滚了一点、该显示的还是这些行：不写版面，直接收工。
      if (!this.stick && anchor && this.fits(this.scroller.scrollTop - this.origin())) this.options.onRange?.(); else this.layout(anchor);
    });
  }

  range(y, overscan = OVERSCAN) {
    return [this.find(Math.max(0, y - overscan)), Math.min(this.items.length, this.find(y + this.scroller.clientHeight + overscan) + 1)];
  }

  fits(y) {
    const [first, last] = this.range(y);
    return first === this.first && last === this.last;
  }

  layout(anchor, overscan) {
    const { scroller } = this;
    if (!scroller.clientHeight) return;
    // 量准新行会改变范围，通常一两轮就稳定。
    for (let pass = 0; pass < 4; pass++) {
      let y;
      if (this.stick) y = this.tops[this.items.length] - scroller.clientHeight;
      else {
        const i = anchor && this.index.get(anchor.key);
        y = i === undefined || i === null ? scroller.scrollTop - this.origin() : this.tops[i] + anchor.offset;
      }
      const [first, last] = this.range(y, overscan);
      const fresh = this.mount(first, last);
      if (!this.measure(fresh)) break;
    }
    this.place();
    this.restore(anchor);
    this.options.onRange?.();
  }

  mount(first, last) {
    const { key, render } = this.options;
    const wanted = new Set();
    for (let i = first; i < last; i++) wanted.add(key(this.items[i]));
    for (const [k, el] of this.rows) {
      if (wanted.has(k)) continue;
      if (el.contains(document.activeElement)) this.scroller.focus({ preventScroll: true });
      this.observer.unobserve(el);
      el.remove();
      this.rows.delete(k);
    }
    const fresh = [];
    let after = this.above;
    for (let i = first; i < last; i++) {
      const k = key(this.items[i]);
      let el = this.rows.get(k);
      if (!el) {
        el = render(this.items[i], this.items[i - 1]);
        this.rows.set(k, el);
        this.observer.observe(el);
        fresh.push(k);
      }
      if (after.nextSibling !== el) after.after(el);
      after = el;
    }
    this.first = first;
    this.last = last;
    this.place();
    return fresh;
  }

  place() {
    this.above.style.height = `${this.tops[this.first] || 0}px`;
    this.below.style.height = `${this.tops[this.items.length] - (this.tops[this.last] || 0)}px`;
  }

  onResize(entries) {
    if (!this.scroller.clientHeight) return;
    const anchor = this.anchor();
    const width = this.scroller.clientWidth;
    const viewportChanged = width !== this.width || entries.some((e) => e.target === this.scroller);
    const keys = width !== this.width ? [...this.rows.keys()] : [];
    this.width = width;
    if (!keys.length) {
      const seen = new Set(entries.map((e) => e.target));
      for (const [k, el] of this.rows) if (seen.has(el)) keys.push(k);
    }
    // 新挂载的行也会收到一次通知；如果已经在 mount 后量过且高度
    // 没变，就不再做整次布局。滚动容器本身变化时仍要重算可见范围。
    if (this.measure(keys) || viewportChanged) this.layout(anchor);
  }

  /** 滚到某一行；offset 是可视区上沿相对这一行顶部的距离。 */
  reveal(key, offset = -80) {
    if (!this.index.has(key)) return;
    this.stick = false;
    this.layout({ key, offset });
  }

  toEnd() {
    this.stick = true;
    this.layout(null);
  }
}
