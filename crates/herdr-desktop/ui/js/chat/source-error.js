// 来源这一轮报的错（余额、登录、限流、超时等）：中文说明、可展开的原文、重发。字段见 bridge.md「消息与内容块」。
import { chevron, element, esc, icon } from '../lib/dom.js';
import { resetTime } from '../lib/format.js';

const SAY = {
  credits: ['余额不足', '这个模型的账户余额不够，这一句没有得到完整回答。充值或换个模型以后再发。'],
  quota: ['额度用完了', '等额度恢复，或换个模型再发。'],
  auth: ['登录失效了', '请到终端重新登录或检查密钥，再发一次。'],
  denied: ['没有权限用这个模型', '换个模型再发，或检查账户的权限。'],
  rate_limit: ['请求太频繁，被限流了', '等一会儿再发。'],
  timeout: ['连接超时', '服务太久没有回应，可以再发一次。'],
  network: ['连不上服务', '检查网络或代理，再发一次。'],
  overloaded: ['服务现在太忙', '等一会儿再发，或换个模型。'],
  model: ['这个模型现在用不了', '换个模型再发。'],
  context: ['对话太长，模型装不下了', '先压缩上下文，或新开一个会话。'],
  other: ['这一轮出错了', '没有得到完整回答。可以看原文，或再发一次。'],
};
const sayOf = ({ kind }) => (Object.hasOwn(SAY, kind) ? SAY[kind] : SAY.other);

const HIDDEN = '〔已隐去〕';
// 宿主应当已经去掉，这里再挡一遍：编号、密钥、地址都不显示。
const SECRET = [
  [/((?:x-)?(?:request|trace|correlation|session|account|organization|user)[_ -]?id|cf-ray|api[_ -]?key|authorization|password|secret|(?:access|refresh|auth)[_ -]?token)(["']?\s*[:=]\s*)(?:bearer\s+)?(?:"[^"\n]*"|'[^'\n]*'|[^\s,;})\]]+)/gi, `$1$2${HIDDEN}`],
  [/\bbearer\s+\S+/gi, HIDDEN],
  [/\b[a-z][a-z0-9+.-]*:\/\/[^\s"'<>)\]]+/gi, HIDDEN],
  [/[\w.+-]+@[\w-]+(?:\.[\w-]+)+/g, HIDDEN],
  [/\b(?:sk|pk|rk|ak|key|req|request|org|proj|user|acct|xai|gsk|ghp|msg)[-_][\w-]{6,}(?:\.{3}[\w-]+|\*+[\w-]*)?/gi, HIDDEN],
  [/\b(?:[a-z0-9-]+\.)+(?:com|net|org|io|ai|cn|dev|app|cloud|local|internal)\b(?::\d+)?/gi, HIDDEN],
  [/\blocalhost(?::\d+)?\b|\b\d{1,3}(?:\.\d{1,3}){3}(?::\d+)?\b|\[[0-9a-f:]*:[0-9a-f:]*\](?::\d+)?/gi, HIDDEN],
  [/\b[0-9a-f]{8}(?:-[0-9a-f]{4}){3}-[0-9a-f]{12}\b|\b(?=\w*\d)[\w-]{28,}/gi, HIDDEN],
  [/(\/Users\/|\/home\/)[^\s/"']+/g, `$1${HIDDEN}`],
];
export const clean = (text) => SECRET.reduce((t, [find, put]) => t.replace(find, put), String(text || '').slice(0, 4000)).trim();

export const errorText = (block) => `${sayOf(block)[0]}\n${clean(block.detail)}`;

export function errorBlock(block, ctx) {
  const [title, what] = sayOf(block);
  const detail = clean(block.detail);
  const back = block.resetsAt > Date.now() ? `大约${resetTime(block.resetsAt)}恢复。` : '';
  const key = `${block.id}/raw`;
  return element(`<div><section class="turn-err" aria-label="${title}">${icon('info')}<div class="say"><b>${title}</b><p>${back}${what}</p>${detail
    ? `<details data-open="${esc(key)}" ${ctx.open.has(key) ? 'open' : ''}><summary>${chevron}<span>看原文</span></summary><pre class="out" tabindex="0">${esc(detail)}</pre></details>` : ''}</div>
    <div class="do">${block.kind === 'auth' ? '<button class="btn" data-do="view" data-id="term">去终端看</button>' : ''}<button class="btn" data-do="resend" hidden></button></div></section></div>`);
}

/** 只有最后一轮的错误能重发：返回那一轮用户说的话，没有就返回 null。 */
export function resendable(messages, i) {
  if (!messages[i].blocks.some((b) => b.type === 'error') || messages.slice(i + 1).some((m) => m.role === 'user')) return null;
  const user = messages.slice(0, i).findLast((m) => m.role === 'user');
  const text = user?.blocks.filter((b) => b.type === 'plain').map((b) => b.text).join('\n') || '';
  const files = user?.blocks.filter((b) => b.type === 'image').length || 0;
  return text || files ? { text, files } : null;
}

/** 有附件的不能直接再发：暂存的文件可能已经清掉，只把文字放回去。 */
export function placeResend(row, said) {
  const button = row.querySelector('[data-do=resend]');
  if (!button) return;
  button.hidden = !said || (said.files > 0 && !said.text);
  button.textContent = said?.files ? '放回输入框' : '重发';
}
