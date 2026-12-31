// 历史消息里的图片：滚进可视区自动取一张缩略图，点开再取原图。地址只能用一次，页面只留画好的小图。
// 约定见 bridge.md「聊天里查看原图和完整工具输出」。
import { call } from '../bridge/index.js';
import { explain } from '../errors.js';
import { element, esc, icon } from '../lib/dom.js';
import { size } from '../lib/format.js';
import { store } from '../store.js';
import { pictureName } from './pictures.js';

const AUTO = 5 * 1048576; // 更大的点了再取
const STAY = 150;         // 在可视区里停这么久才取
const STILL = 120;        // 滚动停下这么久才画，画的时候不和滚动抢
const BUSY = 2;
const KEEP = 12;
const FAR = 700;          // 离开可视区这么远就释放
const [W, H] = [352, 224]; // 两倍于显示尺寸

const wait = (ms) => new Promise((done) => setTimeout(done, ms));
const known = (n) => Number.isSafeInteger(n) && n > 0;

export const hasOriginal = (block) => Boolean(store.capabilities.messageImage && block.imageRef);

/** 出错时能做什么：再试、重新读会话、去终端。 */
export function helpFor({ code }) {
  if (['binding_stale', 'history_stale', 'not_found', 'denied'].includes(code)) return '<button class="btn" data-do="retry">重新读取会话</button>';
  if (['too_large', 'unsupported'].includes(code)) return '<button class="btn" data-do="view" data-id="term">去终端看</button>';
  return '<button class="btn" data-again>重试</button>';
}

export class Originals {
  /** where() 返回当前的 {sessionId, binding}。 */
  constructor(scroller, where) {
    Object.assign(this, { scroller, where });
    this.items = new Map(); // 消息和块 → {box, ref, bytes, thumb, seen, near}
    this.failed = new Set(); // 自动取失败过的引用，不再自动取
    this.queue = [];
    this.busy = 0;
    this.moved = 0;
    this.onScroll = () => { this.moved = performance.now(); };
    scroller.addEventListener('scroll', this.onScroll, { passive: true });
    this.sight = new IntersectionObserver((list) => list.forEach((e) => this.onSight(e)), { root: scroller });
    this.range = new IntersectionObserver((list) => list.forEach((e) => this.onRange(e)), { root: scroller, rootMargin: `${FAR}px 0px` });
  }

  destroy() {
    this.closed = true;
    this.scroller.removeEventListener('scroll', this.onScroll);
    this.sight.disconnect();
    this.range.disconnect();
    for (const it of this.items.values()) clearTimeout(it.timer);
    this.items.clear();
    this.queue = [];
  }

  /** 一次工具调用带回来的图。编号用来传给宿主，spot 只用来在重画时认出是同一个位置。 */
  placeCall(row, c, messageId, blockId, spot) {
    const box = element('<div class="call-pics"></div>');
    c.images.forEach((image, i) => box.append(this.place({ ...image, id: blockId }, messageId, `${blockId}/${spot}/${i}`, c.images.length > 1 ? `图片 ${i + 1}` : '图片')));
    if (c.moreImages > 0) box.append(element(`<span class="more">还有 ${Number(c.moreImages)} 张，可到终端查看</span>`));
    row.append(box);
  }

  /** 一张图的位置。大小固定，取到前后行高不变。 */
  place(block, messageId, spot = block.id, name = pictureName(block.name)) {
    const key = `${messageId}/${spot}`;
    const bytes = known(block.originalBytes) ? block.originalBytes : 0;
    const old = this.items.get(key);
    // 引用换了、大小也不一样，就不是同一张，不能先拿旧图顶着。
    const keep = old && (old.ref === block.imageRef || (bytes && old.bytes === bytes)) ? old : null;
    const box = element(`<button class="shot orig" data-do="original" aria-label="${esc(name)}${bytes ? `，${size(bytes)}` : ''}，点开看原图"><span class="wait">${icon('read')}<span>${bytes ? size(bytes) : esc(name)}</span></span></button>`);
    const it = { key, box, name, bytes, ref: block.imageRef, at: { messageId, blockId: block.id }, thumb: keep?.thumb, from: keep?.from };
    if (old) { clearTimeout(old.timer); this.forget(old); }
    if (it.thumb) box.append(it.thumb); // 重新读过会话时引用会换，先接着显示旧的小图
    box.original = it;
    this.items.set(key, it);
    this.sight.observe(box);
    this.range.observe(box);
    return box;
  }

  forget(it) {
    this.sight.unobserve(it.box);
    this.range.unobserve(it.box);
    if (this.items.get(it.key) === it) this.items.delete(it.key);
  }

  onSight({ target: { original: it }, isIntersecting }) {
    it.seen = isIntersecting;
    clearTimeout(it.timer);
    if (isIntersecting) it.timer = setTimeout(() => { this.queue.push(it); this.next(); }, STAY);
  }

  onRange({ target: { original: it }, isIntersecting }) {
    if (!isIntersecting && it.near) { this.release(it); if (!it.box.isConnected) this.forget(it); }
    it.near = isIntersecting;
  }

  release(it) {
    it.thumb?.remove();
    it.thumb = it.from = null;
  }

  wanted(it) {
    return it.seen && this.items.get(it.key) === it && it.bytes && it.bytes <= AUTO && it.from !== it.ref && !this.failed.has(it.ref);
  }

  async next() {
    while (this.busy < BUSY && this.queue.length) {
      const it = this.queue.pop(); // 后进来的先取：那才是用户正在看的
      if (it.loading || !this.wanted(it)) continue;
      it.loading = true;
      this.busy++;
      this.thumbnail(it).catch(() => { this.failed.add(it.ref); this.release(it); }).finally(() => { it.loading = false; this.busy--; this.next(); });
    }
  }

  async thumbnail(it) {
    const image = await this.fetch(it);
    while (!this.closed && performance.now() - this.moved < STILL) await wait(STILL);
    this.draw(it, image);
    image.removeAttribute('src');
  }

  draw(it, image) {
    if (this.closed || this.items.get(it.key) !== it || !it.near || !this.room(it)) return;
    const { naturalWidth: w, naturalHeight: h } = image;
    const k = Math.max(W / w, H / h);
    const canvas = Object.assign(document.createElement('canvas'), { width: W, height: H });
    canvas.getContext('2d').drawImage(image, (w - W / k) / 2, (h - H / k) / 2, W / k, H / k, 0, 0, W, H);
    it.thumb?.remove();
    it.box.append(canvas);
    it.thumb = canvas;
    it.from = it.ref;
  }

  /** 满了就放掉看不见的那张；全都看得见就不再加。 */
  room(it) {
    const held = [...this.items.values()].filter((x) => x.thumb && x !== it);
    if (held.length < KEEP) return true;
    const spare = held.find((x) => !x.seen);
    if (spare) this.release(spare);
    return Boolean(spare);
  }

  /** 换一个新地址并等它解码好。会话换了绑定，晚到的结果不要。 */
  async fetch({ at, ref }) {
    const { sessionId, binding } = this.where();
    if (!binding) throw { code: 'binding_stale' };
    const { url } = await call('message.image', { sessionId, binding, ...at, imageRef: ref });
    if (this.closed || this.where().binding !== binding) throw { code: 'binding_stale' };
    const image = new Image();
    await new Promise((done, no) => { image.onload = done; image.onerror = () => no({ code: 'unavailable' }); image.src = url; });
    await image.decode?.().catch(() => {});
    return image;
  }

  /** 用户点开的：不管大小，失败要说明。 */
  async open(it) {
    try {
      const image = await this.fetch(it);
      if (it.from !== it.ref) this.draw(it, image);
      return image;
    } catch (err) { throw { say: explain(err, 'image'), help: helpFor(err) }; }
  }
}
