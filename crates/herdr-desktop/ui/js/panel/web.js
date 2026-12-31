// 本机网页预览：地址栏在这里，网页由宿主画在 .w-stage 的位置上，和牧云的页面互相隔开。
import { restRect } from '../lib/slide.js';
import { call, on, send } from '../bridge/index.js';
import { element, esc, icon, statusIcon, toast } from '../lib/dom.js';

const LOCAL = new Set(['localhost', '127.0.0.1', '[::1]']);

/** 只认本机地址；可以只写端口。返回 {url}，或 {error, url?}。 */
export function localUrl(text) {
  let t = text.trim();
  if (/^:?\d{1,5}(\/|$)/.test(t)) t = `localhost:${t.replace(/^:/, '')}`;
  if (!/^[a-z][a-z0-9+.-]*:\/\//i.test(t)) t = `http://${t}`;
  let url;
  try { url = new URL(t); } catch { return { error: 'bad' }; }
  if (!/^https?:$/.test(url.protocol) || url.username || url.password) return { error: 'bad' };
  return LOCAL.has(url.hostname) ? { url: url.href } : { error: 'remote', url: url.href };
}

let owner = null; // 每个窗口只有一个原生网页视图，谁在用
const FAIL = {
  refused: ['连不上', '那边可能还没启动，或换了端口。启动以后点重试。'],
  timeout: ['等了很久没有回应', '服务可能卡住了。'],
  certificate: ['证书有问题，没有打开', '可以改用 http 地址，或用浏览器打开。'],
  failed: ['没能打开', '请重试，或用浏览器打开。'],
};

export class WebPane {
  constructor(tab, { onTitle }) {
    Object.assign(this, { tab, onTitle, state: null, url: '', covered: false, shown: false });
    const button = (act, name, glyph) => `<button type="button" class="icon-btn" data-do="pane" data-act="${act}" aria-label="${name}" title="${name}">${icon(glyph)}</button>`;
    this.el = element(`<div class="w-box"><form class="w-bar">${button('back', '后退', 'left')}${button('forward', '前进', 'right')}${button('reload', '刷新', 'reload')}<input type="text" inputmode="url" aria-label="本机网页地址" placeholder="localhost:3000" autocomplete="off" spellcheck="false">${button('browser', '用浏览器打开', 'out')}</form><div class="w-note"></div><div class="w-stage"></div></div>`);
    this.input = this.el.querySelector('input');
    this.note = this.el.querySelector('.w-note');
    this.stage = this.el.querySelector('.w-stage');
    this.el.querySelector('form').addEventListener('submit', (e) => { e.preventDefault(); this.go(this.input.value); });
    this.input.addEventListener('keydown', (e) => {
      if (e.key === 'Enter' && (e.isComposing || e.keyCode === 229)) e.preventDefault();
      if (e.key === 'Escape') { e.stopPropagation(); this.input.value = this.url; this.input.select(); }
    });
    this.input.addEventListener('focus', () => this.input.select());
    this.off = on('web.state', (state) => { if (owner === this) this.onState(state); });
    this.watch = new ResizeObserver(() => this.move());
    this.watch.observe(this.stage);
    this.render();
  }

  rect() { return restRect(this.stage); }

  async go(text) {
    const { url, error } = localUrl(text);
    if (error) {
      this.put(this.note, `<div class="p-note" role="alert">${error === 'remote' ? `这里只看本机的网页<button class="link" data-do="pane" data-act="browser" data-id="${esc(url)}">用浏览器打开</button>` : '这不是能打开的地址。可以写 localhost:3000，或只写端口。'}</div>`);
      return;
    }
    this.url = url;
    this.input.value = url;
    this.state = { url, loading: true };
    owner = this;
    this.opened = false;
    this.put(this.note, '');
    this.render();
    try { await call('web.open', { url, rect: this.rect() }); this.opened = true; this.sent = undefined; this.sync(); } catch (err) {
      if (owner !== this || this.closed) return;
      this.state = { url, loading: false, error: 'failed' };
      if (err.code === 'url_not_allowed') this.put(this.note, '<div class="p-note" role="alert">这里只看本机的网页。</div>');
      this.render();
    }
  }

  onState(state) {
    const moved = state.loading || (state.url && state.url !== this.url);
    this.state = state;
    const typing = document.activeElement === this.input && this.input.value !== this.url;
    if (state.error !== 'blocked') this.url = state.url || this.url;
    if (!typing) this.input.value = this.url;
    const out = /^https?:\/\//i.test(state.blocked || '') ? state.blocked : '';
    // 同一页随后的状态（加载完、标题变了）不清掉提示，换了页面或重新加载才清。
    if (state.error === 'blocked' || moved) this.put(this.note, state.error === 'blocked' ? `<div class="p-note" role="status"><span class="cut">网页想打开别的网站${out ? `：${esc(out)}` : ''}，没有放行</span>${out ? `<button class="link" data-do="pane" data-act="browser" data-id="${esc(out)}">用浏览器打开</button>` : ''}</div>` : '');
    this.render();
  }

  put(el, html) { if (el.shownHtml !== html) { el.shownHtml = html; el.innerHTML = html; } }

  render() {
    const { state } = this;
    const set = (act, off) => { this.el.querySelector(`[data-act="${act}"]`).disabled = off; };
    set('back', !state?.canBack);
    set('forward', !state?.canForward);
    set('reload', !state);
    set('browser', !this.url);
    const again = this.el.querySelector('[data-act=reload]');
    const name = state?.loading ? '停止' : '刷新';
    if (again.title !== name) { again.innerHTML = icon(state?.loading ? 'x' : 'reload'); again.title = name; again.setAttribute('aria-label', name); }
    const fail = FAIL[state?.error];
    this.live = Boolean(state && !fail);
    this.put(this.stage, fail ? `<div class="p-state" role="alert"><h2>${fail[0]}${state.error === 'refused' ? ` ${esc(new URL(this.url).host)}` : ''}</h2><p>${fail[1]}</p><div class="do"><button class="btn primary" data-do="pane" data-act="retry">重试</button><button class="btn" data-do="pane" data-act="browser">用浏览器打开</button></div></div>`
      : !state ? '<div class="p-state" role="status"><h2>看本机正在运行的网页</h2><p>在上面写地址或端口，例如 localhost:3000。只能打开这台电脑上的网页，网页碰不到牧云里的内容。</p></div>'
        : state.loading ? `<div class="now" role="status">${statusIcon('running')}正在打开</div>` : '');
    this.onTitle(this.title);
    this.sync();
  }

  get title() { return this.state?.title || (this.url ? new URL(this.url).host : '网页预览'); }

  act(name, id) {
    if (name === 'reload') send('web.go', { action: this.state?.loading ? 'stop' : 'reload' });
    else if (name === 'back' || name === 'forward') send('web.go', { action: name });
    else if (name === 'retry') this.go(this.url);
    else if (name === 'browser') call('app.openUrl', { url: id || this.url }).catch(() => toast('没能打开浏览器'));
  }

  reload() { this.act('reload'); }

  /* ---------- 原生视图的位置和显示 ---------- */
  move() { if (owner === this && this.opened && this.shown && this.live) send('web.update', { rect: this.rect() }); }

  sync() {
    if (owner !== this || !this.opened) return;
    const visible = Boolean(this.shown && this.live && !this.covered);
    if (visible === this.sent) return;
    this.sent = visible;
    send('web.update', visible ? { rect: this.rect(), visible } : { visible });
  }

  setShown(on) {
    if (this.shown === on) return;
    this.shown = on;
    // 期间别的项目用过这个视图，回来时重新打开。
    if (on && this.state && owner !== this) this.go(this.url); else this.sync();
    if (on && !this.state) requestAnimationFrame(() => { if (this.shown && !this.state) this.input.focus(); });
  }
  setCovered(test) { this.covered = this.shown && test(this.stage.getBoundingClientRect()); this.sync(); }

  destroy() {
    this.closed = true;
    this.off();
    this.watch.disconnect();
    if (owner === this) { owner = null; send('web.close'); }
  }
}
