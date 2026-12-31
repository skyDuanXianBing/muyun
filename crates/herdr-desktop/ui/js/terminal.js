// 终端：真正的内容由宿主画在页面上方，这里只提供位置和遮挡情况。
// 宿主没有原生视图时（例如浏览器演示），显示它给的文字。
import { $, esc, statusIcon } from './lib/dom.js';
import { restRect } from './lib/slide.js';
import { call, on, send } from './bridge/index.js';
import { explain } from './errors.js';
import { Transcript } from './chat/transcript.js';

const TONE = { dim: 'dim', user: 'u', add: 'p', del: 'm', ok: 'ok', warn: 'hot', accent: 'hi', strong: 'b', rule: 'rule' };

export class TerminalView {
  constructor(host, session) {
    this.host = host;
    this.session = session;
    this.visible = true;
    host.innerHTML = `<div class="term" id="term" tabindex="0" role="region" aria-label="终端"><div class="now" role="status">${statusIcon('running')}正在打开终端</div></div>`;
    this.box = $('#term');
    this.watch = new ResizeObserver(() => this.move());
    this.watch.observe(this.box);
    this.finishDrag = () => { if (this.deferred) this.move(); };
    $('#win').addEventListener('gripend', this.finishDrag);
    this.off = on('terminal.lines', (d) => { if (d.sessionId === this.session.id) this.draw(d.lines); });
    this.attach();
  }

  rect() { return restRect(this.box); }

  async attach() {
    // No pane exists yet while the history submit job is restoring it.
    // Only attach to the confirmed row. Never start a second resume here.
    const until = Date.now() + 20000;
    while (!this.session.live && Transcript.restoring(this.session.id) && Date.now() < until) {
      await new Promise((resolve) => setTimeout(resolve, 100));
      if (this.closed) return;
    }
    try {
      const reply = await call('terminal.attach', { sessionId: this.session.id, rect: this.rect() });
      if (this.closed) return;
      this.native = reply.mode === 'native';
      this.box.classList.toggle('native', this.native);
      if (this.native) { this.box.replaceChildren(); this.move(); } else this.draw(reply.lines);
    } catch (err) {
      if (this.closed) return;
      this.watch.disconnect();
      if (this.session.provisional) {
        this.host.innerHTML = '<div class="scroll"><div class="col"><div class="err" role="status"><h2>还不能确认这个终端</h2><p>请到 Herdr 原窗格查看。</p><div class="do"><button class="btn primary" data-do="view" data-id="chat">回到聊天</button></div></div></div></div>';
        return;
      }
      this.host.innerHTML = `<div class="scroll"><div class="col"><div class="err" role="alert"><h2>没有可以显示的终端</h2><p>${esc(explain(err, 'terminal'))}</p><div class="do"><button class="btn primary" data-do="view" data-id="chat">回到聊天</button></div></div></div></div>`;
    }
  }

  draw(lines) {
    const follow = !this.drawn || this.box.scrollHeight - this.box.scrollTop - this.box.clientHeight < 24;
    this.drawn = true;
    this.box.innerHTML = lines.map((l) => `<div class="${TONE[l.tone] || ''}">${esc(l.text)}</div>`).join('');
    if (follow) this.box.scrollTop = this.box.scrollHeight;
  }

  move() {
    if (!this.native || this.closed) return;
    this.deferred = $('#win').classList.contains('dragging');
    send('terminal.update', { rect: this.rect(), deferResize: this.deferred });
  }

  /** 会话换编号后宿主保留原来的附着，这里只换名字。 */
  setSession(session) { this.session = session; }

  /** 菜单、弹层或面板盖在上面时先隐藏原生视图，否则会被它挡住。 */
  setCovered(covered) {
    if (!this.native || this.visible === !covered) return;
    this.visible = !covered;
    send('terminal.update', { visible: this.visible });
  }

  destroy() {
    // 键盘切走时指针可能还按在分界上，先提交最后一次位置，再交还终端。
    const win = $('#win');
    if (win.classList.contains('dragging')) win.dispatchEvent(new Event('gripcancel'));
    this.closed = true;
    $('#win').removeEventListener('gripend', this.finishDrag);
    this.off();
    this.watch.disconnect();
    send('terminal.detach');
  }
}
