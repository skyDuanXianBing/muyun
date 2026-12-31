// 没发出去时说清三件事：怎么了、消息在哪、接下来点什么。
import { esc, icon } from '../lib/dom.js';

const TERMINAL = { run: 'view', id: 'term', label: '去终端看' };
const RELOAD = { run: 'retry', label: '重新读取', primary: true };
const RETRY = { run: 'deliver', id: 'now', label: '重试' };

/** 返回 {title, detail, actions}；没有专门说法的返回 null，由调用方显示一句话。 */
function describe(code, { can, clearable }) {
  switch (code) {
    case 'agent_working': {
      const actions = [can('queue') && { run: 'deliver', id: 'queue', label: '排队发送', primary: true }, can('steer') && { run: 'deliver', id: 'steer', label: '立即插话' }].filter(Boolean);
      return { title: '它正在处理上一件事', detail: actions.length ? '消息没有发出。可以排到这一轮结束后，也可以现在就告诉它。' : '消息没有发出，等它做完再发。', actions };
    }
    case 'terminal_draft': return {
      title: '终端里还有一段没发的内容', detail: `可能是没发完的，也可能是按两下 Esc 回退留下的。为了不和它混在一起，这条消息没有发出，已退回输入框。${clearable ? '' : '到终端发掉或删掉它，再回来发。'}`,
      actions: [{ ...TERMINAL, primary: true }, clearable && { run: 'clear-send', label: '清空并发送' }].filter(Boolean),
    };
    case 'composer_unrecognized': return { title: '没找到终端里的输入框', detail: '那边可能开着菜单或别的界面。消息没有发出，已退回输入框，处理完再发。', actions: [{ ...TERMINAL, primary: true }, RETRY] };
    case 'screen_changing': return { title: '终端画面一直在变', detail: '消息没有发出，等它停下来再试。', actions: [{ ...RETRY, primary: true }, TERMINAL] };
    case 'status_unknown': return { title: '看不出它现在是空闲还是在运行', detail: '为了不打断它，消息没有发出。', actions: [{ ...RETRY, primary: true }, TERMINAL] };
    case 'busy': return { title: '现在还不能发送', detail: '它可能正在运行，或终端里有没处理完的内容。消息没有发出。', actions: [{ ...TERMINAL, primary: true }, RETRY] };
    case 'awaiting': return { title: '它在等你确认', detail: '处理完确认，就能继续聊。', actions: [{ ...TERMINAL, label: '打开终端', primary: true }] };
    case 'blocked': return { title: '它在等你确认', detail: '消息没有发出，已退回输入框。先处理确认，再发一次。', actions: [{ ...TERMINAL, label: '打开终端', primary: true }] };
    case 'binding_stale': return { title: '会话记录刚刚变过', detail: '可能在终端里回退过，或换了会话。消息没有发出，已退回输入框。重新读取，核对后再发。', actions: [RELOAD, TERMINAL] };
    case 'not_ready': return { title: '还在核对这个会话', detail: '消息没有发出，已退回输入框。稍等一下再发。', actions: [RETRY] };
    case 'unsupported_type': return { title: '这个 agent 收不了这种附件', detail: '消息没有发出，已退回输入框。去掉附件再发，或把文件路径写在消息里。', actions: [] };
    case 'unsupported': return { title: '这条消息不能在这里发', detail: '消息没有发出，已退回输入框。请到终端里发。', actions: [{ ...TERMINAL, primary: true }] };
    default: return null;
  }
}

export const noticeHtml = ({ title, detail = '', actions = [], tone = '' }) => `<div class="dock-note ${tone}" role="alert">${icon('info')}<div class="say"><b>${esc(title)}</b>${detail ? `<span>${esc(detail)}</span>` : ''}</div>${actions.length ? `<div class="do">${actions.map((a) => `<button class="btn small${a.primary ? ' primary' : ''}" data-do="${a.run}"${a.id ? ` data-id="${a.id}"` : ''}>${a.label}</button>`).join('')}</div>` : ''}<button class="icon-btn" data-do="note-close" aria-label="关闭提示">${icon('x')}</button></div>`;

/** alone 为假时退回来的内容接在了另一份草稿后面，不能给会直接发送的按钮。终端里没清干净时也只能先去终端。 */
export function failureHtml(failure, { can }) {
  const known = describe(failure.code, { can, clearable: failure.clearable });
  if (!known) return '';
  if (failure.residue) return noticeHtml({ ...known, detail: '消息没有发出。终端输入框里还留着刚才放进去的内容，删掉后再发。', actions: [{ ...TERMINAL, primary: true }] });
  if (failure.code === 'agent_working' && failure.withImages) return noticeHtml({ ...known, detail: `带附件的消息不能排队或插话，${failure.alone === false ? '已经接在输入框原有内容的后面' : '已退回输入框'}，等它这一轮结束再发。`, actions: [] });
  if (failure.alone === false) return noticeHtml({ ...known, detail: '消息没有发出，已经接在输入框原有内容的后面。', actions: known.actions.filter((a) => a.run === 'view' || a.run === 'retry') });
  return noticeHtml(known);
}
export const plainHtml = (text, action = '', calm = false) => `<div class="dock-note${calm ? ' calm' : ''}" role="${calm ? 'status' : 'alert'}"><span>${esc(text)}</span>${action}<button class="icon-btn" data-do="note-close" aria-label="关闭提示">${icon('x')}</button></div>`;
