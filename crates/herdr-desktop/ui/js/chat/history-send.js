// A click while the history view is being verified is local intent, not a
// server operation. Keep the draft in place until this exact view is usable.
import { esc } from '../lib/dom.js';
import { explain } from '../errors.js';
import { store } from '../store.js';

const retry = '<button class="link" data-do="retry">重试</button>';
const cancel = '<button class="link" data-do="cancel-pending">取消发送</button>';

export class HistorySend {
  constructor(view) { this.view = view; }

  defer(options) {
    const { data, composer } = this.view;
    if (!data.historyRead || data.binding) return false;
    if (!this.intent && data.status === 'loading') {
      const { text, files } = composer.draft;
      this.intent = { ticket: data.ticket, text, ids: files.map((f) => f.id), options };
      this.view.renderLive();
    }
    return true;
  }

  cancel() {
    this.intent = null;
    this.view.renderLive();
    this.view.composer.focus();
  }

  // A new read, navigation, changed draft or lost permission cancels the
  // original click. Retrying a failed read never resurrects it.
  sync() {
    const { data, composer, session } = this.view;
    const intent = this.intent;
    if (intent && (intent.ticket !== data.ticket || data.status === 'error' || data.canSubmit === false && data.binding)) this.intent = null;
    if (this.intent && data.binding) {
      this.intent = null;
      queueMicrotask(() => {
        if (this.view.closed || this.view.composer !== composer || data.ticket !== intent.ticket || !data.binding) return;
        const { text, files } = composer.draft;
        if (composer.composing || intent.text !== text || intent.ids.length !== files.length || files.some((f, i) => f.id !== intent.ids[i]) || composer.busy) {
          this.view.note('草稿或会话状态有变化，消息没有发送。请核对后再发。');
        } else composer.submit(intent.options);
      });
    }
    const expired = data.resumeOnly && !session.live && !(store.recent.get(data.id) > Date.now());
    const failed = data.historyRead && data.status === 'error';
    const denied = data.historyRead && data.binding && data.canSubmit === false;
    let line = '';
    if (data.resuming) line = '正在恢复，好了就发送';
    else if (data.historyRead && !data.binding && !failed) {
      const waiting = data.slow ? '还在等后台核对会话记录' : '正在读取会话记录并核对身份';
      line = this.intent ? `${waiting}，核对后恢复并发送。 ${cancel}` : `${waiting}，可以先写消息`;
    } else if (failed) {
      const why = data.error?.code === 'open_timeout' ? '等后台返回会话记录超时。' : explain(data.error, 'session', session.source);
      line = `没能读取这个会话的记录。${esc(why)} 消息没有发送，草稿已保留。 ${retry}`;
    } else if (expired) line = `临时恢复已过期，请先打开一个 ${esc(session.source)} 再重试。 ${retry}`;
    else if (denied) line = `当前连接不能发送，草稿已保留。 ${retry}`;
    else if (!session.live && !data.reopening && !data.starting && !data.firstRead) {
      line = data.resumeOnly ? '仅显示本窗缓存。发送时会恢复会话。' : '会话已关闭，发送时会自动恢复';
    }
    this.view.put('#historyStatus', line ? `<div class="now">${line}</div>` : '');
    return Boolean(this.intent || failed || denied || expired);
  }
}
