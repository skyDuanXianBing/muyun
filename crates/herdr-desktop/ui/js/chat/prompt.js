// 等待确认的卡片：要做什么、在哪里、全文，以及和终端里一致的选项。
import { esc, icon, statusIcon } from '../lib/dom.js';
import { explain } from '../errors.js';
import { renderMarkdown } from '../content/markdown.js';
import { diffHtml } from './blocks.js';
import { wantsSend } from './send-key.js';

const FOLD = 8;
const SHORT = 10;

/** 正文没显示全时，不能选会放行的那几项；拒绝和取消不受影响。 */
export const barred = (prompt, option) => Boolean(prompt.body?.truncated && (option.role === 'allow' || option.risky));
/** 自己写的文字跟着哪一项走；没有就是单独的回答。 */
export const ownerOf = (prompt) => prompt.options?.find((o) => o.id === prompt.input?.optionId);

const CUT = '<p>内容没有显示全，不能在这里允许。<button class="link" data-do="view" data-id="term">去终端看全文</button></p>';

function bodyHtml(prompt, whole, answerable) {
  const { body } = prompt;
  if (!body?.text) return body?.truncated ? CUT : '';
  const lines = body.text.split('\n');
  const long = lines.length > FOLD || body.text.length > 700;
  const inner = body.type === 'diff' ? diffHtml(body.text) : esc(body.text);
  // Markdown 由 paintBody 填进去，这里只留位置。
  const box = body.type === 'markdown' ? ['div', 'md', '说明全文', ''] : ['pre', body.type, body.type === 'diff' ? '改动全文' : body.type === 'command' ? '命令全文' : '全文', inner];
  return `<${box[0]} class="ask-body ${box[1]}${long && !whole ? ' fold' : ''}" tabindex="0" aria-label="${box[2]}">${box[3]}</${box[0]}>${long ? `<button class="link" data-do="ask-more" data-key="ask-more" aria-expanded="${whole}">${whole ? '收起' : `展开全文（${lines.length} 行）`}</button>` : ''}${!body.truncated ? '' : answerable && prompt.options?.some((o) => barred(prompt, o)) ? CUT : '<p>后面还有内容没显示，可以到终端看。</p>'}`;
}

/** 计划这类 Markdown 正文：和聊天正文用同一套清洗和显示。 */
export function paintBody(box, { prompt }, ctx) {
  const host = box.querySelector('.ask-body.md');
  if (!host || host.firstChild) return;
  try { renderMarkdown(host, prompt.body.text, ctx); } catch { host.textContent = prompt.body.text; host.classList.add('raw'); }
}

function optionsHtml(prompt, live, off, cancel) {
  const { options = [], multi } = prompt;
  if (!options.length) return '';
  const row = options.length <= 3 && !multi && options.every((o) => !o.note && [...o.label].length <= SHORT);
  const lead = options.findIndex((o) => o.role === 'allow' && !o.risky);
  const shut = (o) => (barred(prompt, o) ? ' disabled title="内容没有显示全，不能在这里选"' : off);
  if (row) return `<div class="do">${options.map((o, i) => `<button class="btn${i === lead ? ' primary' : ''}${o.risky ? ' risky' : ''}" data-do="answer" data-id="${esc(o.id)}" data-key="ask-${i}"${shut(o)}>${esc(o.label)}</button>`).join('')}${cancel}</div>`;
  return `<div class="ask-list"${multi ? ' role="group" aria-label="可以选多个"' : ''}>${options.map((o, i) => {
    const on = live.picked.has(o.id);
    return `<button class="ask-opt${o.risky ? ' risky' : ''}" data-do="${multi ? 'answer-pick' : 'answer'}" data-id="${esc(o.id)}" data-key="ask-${i}"${multi ? ` role="checkbox" aria-checked="${on}"` : ''}${shut(o)}><span class="no" aria-hidden="true">${multi ? (on ? icon('check') : '') : i + 1}</span><span class="lbl">${esc(o.label)}${o.note ? `<small>${esc(o.note)}</small>` : ''}</span></button>`;
  }).join('')}</div>`;
}

export function promptHtml(live, source) {
  const { prompt, answering, answerable } = live;
  if (!prompt) return '';
  const off = ['sending', 'sent', 'uncertain'].includes(answering) ? ' disabled' : ''; // 不确定有没有按到时也不能再按
  const owner = ownerOf(prompt);
  const fill = answerable && (prompt.input || prompt.kind === 'text');
  const send = answerable && (fill || prompt.multi);
  const cancel = answerable && prompt.cancellable ? `<button class="btn" data-do="answer-cancel" data-key="ask-cancel"${off}>取消</button>` : '';
  const options = answerable ? optionsHtml(prompt, live, off, send ? '' : cancel) : '<p>这里只能看，要选的话请到终端。</p>';
  const inRow = !send && options.startsWith('<div class="do">');
  const state = {
    sending: `<div class="now">${statusIcon('running')}${live.cancelled ? '正在取消' : '正在回答'}</div>`,
    sent: `<div class="now">${statusIcon('running')}${live.cancelled ? '已经取消' : '已经回答，等它继续'}</div>`,
    uncertain: '<p class="bad">不确定有没有选上，请到终端看一下。这里先不能再选，免得重复。</p>',
    failed: `<p class="bad">${esc(explain(live.answerError, 'prompt'))}</p>`,
  }[answering] || '';
  return `<section class="ask live" role="group" aria-labelledby="askHead" tabindex="-1">
    <div class="hd">${statusIcon('waiting')}<span id="askHead">${esc(source)}${prompt.kind === 'approve' ? ' ' : ' 问：'}${esc(prompt.title)}</span>${prompt.step ? `<span class="step">第 ${Number(prompt.step.index)} 题，共 ${Number(prompt.step.total)} 题</span>` : ''}<button class="link" data-do="view" data-id="term">去终端看</button></div>
    <div class="ask-in">${prompt.why ? `<p>${esc(prompt.why)}</p>` : ''}${prompt.cwd ? `<p class="cwd" title="${esc(prompt.cwd)}">${icon('folder')}<span class="cut mono">${esc(prompt.cwd)}</span></p>` : ''}
    ${bodyHtml(prompt, live.whole, answerable)}
    ${options}
    ${fill ? `<label class="ask-fill"><span>${esc(prompt.input?.label || (owner ? `选“${owner.label}”时一起告诉它` : prompt.options?.length ? '或者自己写' : '你的回答'))}</span><textarea id="askText" rows="1" placeholder="${esc(prompt.input?.placeholder || '')}"${owner && barred(prompt, owner) ? ' disabled' : off}>${esc(live.typed)}</textarea></label>` : ''}
    ${send || (cancel && !inRow) ? `<div class="do">${send ? `<button class="btn${prompt.options?.some((o) => o.role === 'allow') ? '' : ' primary'}" data-do="answer-send" id="askSend" data-key="ask-send"${off || (!live.typed.trim() && !live.picked.size ? ' disabled' : '')}>回答</button>` : ''}${cancel}</div>` : ''}
    <div class="ask-state" role="status">${state}</div></div></section>`;
}

/** 数字键选对应的一项；只在焦点已经在卡片里时有效，不会误选。 */
export function promptKey(e, box) {
  if (e.isComposing || e.keyCode === 229 || e.repeat) return;
  if (e.target.id === 'askText') {
    if (wantsSend(e)) { e.preventDefault(); box.querySelector('#askSend:not(:disabled)')?.click(); }
    return;
  }
  if (e.metaKey || e.ctrlKey || e.altKey) return;
  if (/^[1-9]$/.test(e.key)) box.querySelector(`[data-key="ask-${e.key - 1}"]:not(:disabled)`)?.click();
}
