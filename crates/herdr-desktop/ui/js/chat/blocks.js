// 一条消息里的各种内容块 → 元素。块的数据结构见 bridge.md「消息与内容块」。
import { chevron, element, esc, icon, statusIcon } from '../lib/dom.js';
import { fileLink, renderMarkdown, renderPlain } from '../content/markdown.js';
import { known, resolve } from '../content/resolver.js';
import { size } from '../lib/format.js';
import { store } from '../store.js';
import { hasOriginal } from './originals.js';
import { hasOutput } from './outputs.js';
import { nameTag, picture, pictureName } from './pictures.js';
import { errorBlock } from './source-error.js';

const VERB = { read: '读取', run: '运行', edit: '修改', search: '搜索', web: '访问网页', other: '调用' };
const UNIT = { read: '个文件', run: '条命令', edit: '个文件', search: '次', web: '次', other: '个工具' };
const ICON = { read: 'read', run: 'run', edit: 'edit', search: 'search', web: 'web', other: 'run' };

const summary = (calls) => Object.keys(VERB)
  .map((k) => [k, calls.filter((c) => (VERB[c.kind] ? c.kind : 'other') === k).length])
  .filter(([, n]) => n).map(([k, n]) => `${VERB[k]} ${n} ${UNIT[k]}`).join('，');

/** 工具过程显示多少：brief 只说几步，normal 说做了什么，full 直接列出每一步。 */
function toolsLine(calls, detail) {
  const failed = calls.filter((c) => c.state === 'failed').length;
  return detail === 'brief' ? `${calls.length} 步${failed ? `，${failed} 步失败` : ''}` : summary(calls);
}

const sign = { '+': 'p', '-': 'm', '@': 'h' };
export const diffHtml = (diff) => diff.split('\n').map((l) => `<span class="${sign[l[0]] || ''}">${esc(l) || ' '}</span>`).join('');

const PART = 200;
const WIDE = /[\u1100-\u115f\u2e80-\ua4cf\uac00-\ud7a3\uf900-\ufaff\ufe30-\ufe6f\uff00-\uff60\uffe0-\uffe6]|[\ud83c-\ud83e][\udc00-\udfff]/g;
/** 大约占几个半角字符宽，宁可多算。 */
const cells = (line) => line.length + (line.match(WIDE)?.length || 0) + (line.match(/\t/g)?.length || 0) * 7;

/** 长差异按段放，看不见的段不排版。行高固定，总宽先按最长的一行定好，滚动时不会变。 */
function diffParts(diff) {
  const lines = diff.split('\n');
  if (lines.length <= PART) return `<div>${diffHtml(diff)}</div>`;
  let html = '';
  for (let i = 0; i < lines.length; i += PART) {
    const part = lines.slice(i, i + PART);
    html += `<div class="part" style="contain-intrinsic-height:${part.length * 20}px">${diffHtml(part.join('\n'))}</div>`;
  }
  return `<div style="min-width:max(100%, calc(${lines.reduce((n, l) => Math.max(n, cells(l)), 0)}ch + 2 * var(--sp-4)))">${html}</div>`;
}
const picturesOf = (c) => (store.capabilities.messageImage && Array.isArray(c.images) ? c.images.filter((x) => x.imageRef) : []);
const plusMinus = (a, b) => `<span class="pm" aria-label="增加 ${a} 行，删除 ${b} 行"><span class="a">+${a}</span><span class="b">−${b}</span></span>`;

/** ctx: {scope, open:Set, source, live, detail, messageId, originals, outputs} */
export function buildBlock(block, ctx) {
  const make = MAKERS[block.type] || MAKERS.unknown;
  const el = make(block, ctx);
  el.classList.add('item');
  el.blockData = block;
  return el;
}

/** 能就地更新就返回 true；否则由调用方重建。 */
export function updateBlock(el, block, ctx) {
  if (block.type !== 'text' || el.blockData?.type !== 'text') return false;
  renderMarkdown(el, block.md, ctx);
  el.blockData = block;
  return true;
}

const MAKERS = {
  text(block, ctx) {
    const el = element('<div class="md"></div>');
    renderMarkdown(el, block.md, ctx);
    return el;
  },

  plain(block, ctx) {
    const el = element('<div><div class="bubble"></div></div>');
    renderPlain(el.firstChild, block.text, ctx);
    return el;
  },

  image(block, ctx) {
    const name = pictureName(block.name);
    if (!block.url && hasOriginal(block)) {
      const el = element('<div></div>');
      el.append(ctx.originals.place(block, ctx.messageId));
      return el;
    }
    if (!block.url) {
      const much = Number.isSafeInteger(block.originalBytes) && block.originalBytes > 0 ? `（${size(block.originalBytes)}）` : '';
      return element(`<div>${nameTag(name + much).outerHTML}</div>`);
    }
    const el = element('<div></div>');
    const box = picture(block.url, name);
    box.firstChild.dataset.do = 'zoom';
    el.append(box);
    return el;
  },

  tools(block, ctx) {
    const key = (k = '') => `${block.id}${k}`;
    const open = (k) => (ctx.open.has(key(k)) ? 'open' : '');
    // 默认就展开的，记下的是“用户收起过”。
    const full = ctx.detail === 'full';
    const whole = full ? (ctx.open.has(`!${key()}`) ? '' : 'open') : open('');
    const el = element(`<div><details class="tools" data-open="${esc(key())}"${full ? ' data-full' : ''} ${whole}><summary>${chevron}<span class="cut">${toolsLine(block.calls, ctx.detail)}</span></summary><div class="calls">${block.calls.map((c, i) =>
      `<details class="call" data-open="${esc(key(`/${i}`))}" ${open(`/${i}`)}><summary>${c.state === 'running' ? statusIcon('running') : icon(ICON[c.kind] || 'run')}<span class="what">${VERB[c.kind] || esc(c.name || '调用')}</span><span class="mono cut">${esc(c.target)}</span><span class="note${c.state === 'failed' ? ' c-fail' : ''}">${esc([c.note || (c.state === 'failed' ? '失败' : ''), picturesOf(c).length && `${picturesOf(c).length + (c.moreImages > 0 ? c.moreImages : 0)} 张图`].filter(Boolean).join(' · '))}</span></summary><div class="out" tabindex="0"${!c.output && !hasOutput(c) && picturesOf(c).length ? ' hidden' : ''}>${esc(c.output || '没有输出')}${hasOutput(c) ? '\n…' : c.truncated ? `\n…（${Number.isSafeInteger(c.originalBytes) ? `原输出 ${size(c.originalBytes)}，` : ''}后面的输出没有显示，可到终端查看）` : ''}</div></details>`).join('')}</div></details></div>`);
    const rows = el.querySelectorAll('.call');
    block.calls.forEach((c, i) => { if (hasOutput(c)) ctx.outputs.place(rows[i], c, { messageId: ctx.messageId, blockId: block.id }); });
    block.calls.forEach((c, i) => { const images = picturesOf(c); if (images.length) ctx.originals.placeCall(rows[i], { ...c, images }, ctx.messageId, block.id, i); });
    return el;
  },

  files(block, ctx) {
    const sum = block.files.reduce((n, f) => [n[0] + f.added, n[1] + f.removed], [0, 0]);
    const el = element(`<div><div class="files"><div class="files-head">${icon('diff')}<span>改动了 ${block.files.length} 个文件</span>${plusMinus(...sum)}</div>${block.files.map((f, i) => {
      const on = ctx.open.has(`${block.id}/${i}`);
      return `<div class="file"><div class="file-row"><span class="path cut" title="${esc(f.path)}">${esc(f.path)}</span>${plusMinus(f.added, f.removed)}${f.diff ? `<button class="see" data-do="diff" data-key="${esc(`${block.id}/${i}`)}" aria-expanded="${on}">${on ? '收起' : '查看变更'}</button>` : ''}</div>${f.diff ? `<div class="diff" tabindex="0" ${on ? '' : 'hidden'}>${on ? diffParts(f.diff) : ''}</div>` : ''}</div>`;
    }).join('')}</div></div>`);
    // 文件还在才可点；已经删掉的只显示名字。
    el.querySelectorAll('.path').forEach((cell, i) => {
      const { path } = block.files[i];
      const place = (entry) => {
        if (!entry) return;
        const a = fileLink(entry, document.createTextNode(path), ctx.scope);
        a.querySelector('.ic').remove();
        a.className = '';
        cell.replaceChildren(a);
      };
      const hit = known(ctx.scope, path);
      if (hit === undefined) resolve(ctx.scope, path).then(place); else place(hit);
    });
    return el;
  },

  ask(block, ctx) {
    // 认不全选项时的退路。能在聊天里回答的确认由 prompt.js 显示在输入框上方。
    return element(`<div><section class="ask" aria-label="等待确认"><div class="hd">${statusIcon('waiting')}${esc(ctx.source)} ${esc(block.what || '在等你确认')}</div>${block.why ? `<p>${esc(block.why)}</p>` : ''}${block.detail ? `<pre>${esc(block.detail)}</pre>` : ''}<div class="do"><button class="btn primary" data-do="view" data-id="term">去终端确认</button></div></section></div>`);
  },

  error: errorBlock,
  notice: (block) => element(`<div class="note-line">${esc(block.text)}</div>`),
  interrupted: () => element('<div class="note-line">已中断</div>'),
  unknown: () => element('<div class="note-line">这里有一段暂时不能显示的内容，可在终端查看</div>'),
};

export function toggleDiff(button, open) {
  const file = button.closest('.file');
  const box = file.querySelector('.diff');
  // 展开时才生成，没人看的差异不占滚动的时间。
  if (!box.firstChild) box.innerHTML = diffParts(button.closest('.item').blockData.files[[...file.parentNode.querySelectorAll('.file')].indexOf(file)].diff);
  box.hidden = !box.hidden;
  open[box.hidden ? 'delete' : 'add'](button.dataset.key);
  button.setAttribute('aria-expanded', String(!box.hidden));
  button.textContent = box.hidden ? '查看变更' : '收起';
}
