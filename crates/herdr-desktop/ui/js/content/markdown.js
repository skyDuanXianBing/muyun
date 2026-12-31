// Markdown → 安全的 DOM。聊天和文件预览共用。
//
// 顺序固定：解析 → 按顶层块切开 → 每块清洗 → 换成应用自己的组件 → 放进页面。
// 内容不可信，所以按钮、图、公式、文件链接都在清洗之后由这里的代码生成，
// 原文里写的 data-*、id、style、自定义 class 一律不保留。
import { element, esc, icon } from '../lib/dom.js';
import { iconFor } from '../lib/file-types.js';
import { load, ready } from '../lib/vendor.js';
import { diagram } from './diagram.js';
import { canPaint, paint, prepare } from './highlight.js';
import { findPaths, looksLikePath, splitLine } from './paths.js';
import { known, resolve } from './resolver.js';

const KEEP_CLASS = /^(language-[\w+#-]+|num|mid|task|math|block|box|on)$/;
const cleaned = new Map();
let parser = null;

export async function prepareMarkdown() {
  await Promise.all([load('markdown'), load('purify')]);
  parser ||= createParser();
}

function createParser() {
  const md = ready('markdown')({ html: true, linkify: true, breaks: false });
  md.linkify.set({ fuzzyLink: false, fuzzyEmail: false });
  // 默认的检查会拒绝 file:，这里放行后由 upgradeLink 决定怎么处理。
  md.validateLink = (url) => !/^\s*(javascript|vbscript|data):/i.test(url) || /^data:image\/(png|jpeg|gif|webp);/i.test(url);
  mathPlugin(md);
  md.core.ruler.after('inline', 'tasks', tasksRule);
  const align = (tokens, i, options, env, self) => {
    const style = tokens[i].attrGet('style') || '';
    tokens[i].attrs = null;
    if (style.includes('right')) tokens[i].attrSet('class', 'num');
    if (style.includes('center')) tokens[i].attrSet('class', 'mid');
    return self.renderToken(tokens, i, options);
  };
  md.renderer.rules.th_open = align;
  md.renderer.rules.td_open = align;
  md.renderer.rules.fence = (tokens, i) => `<pre><code class="language-${esc((tokens[i].info.trim().split(/\s+/)[0] || 'text').replace(/[^\w+#-]/g, ''))}">${esc(tokens[i].content)}</code></pre>`;
  return md;
}

/** - [ ] 与 - [x]。 */
function tasksRule(state) {
  const { tokens } = state;
  for (let i = 2; i < tokens.length; i++) {
    const m = tokens[i].type === 'inline' && tokens[i - 1].type === 'paragraph_open' && tokens[i - 2].type === 'list_item_open' && /^\[([ xX])\]\s+/.exec(tokens[i].content);
    if (!m || tokens[i].children[0]?.type !== 'text') continue;
    tokens[i - 2].attrSet('class', 'task');
    tokens[i].children[0].content = tokens[i].children[0].content.slice(m[0].length);
    const box = new state.Token('html_inline', '', 0);
    box.content = `<span class="box${m[1] === ' ' ? '' : ' on'}"></span>`;
    tokens[i].children.unshift(box);
  }
}

/** $…$ 与 $$…$$。金额之类（$5 到 $10）不算公式。 */
function mathPlugin(md) {
  md.inline.ruler.after('escape', 'math', (state, silent) => {
    const { src, pos, posMax } = state;
    if (src[pos] !== '$') return false;
    const wide = src[pos + 1] === '$';
    const from = pos + (wide ? 2 : 1);
    if (!wide && /\s/.test(src[from] || ' ')) return false;
    let end = from;
    for (;;) {
      end = src.indexOf(wide ? '$$' : '$', end);
      if (end < 0 || end > posMax) return false;
      if (src[end - 1] !== '\\') break;
      end++;
    }
    const tex = src.slice(from, end);
    if (!tex.trim() || (!wide && (/\s$/.test(tex) || /\d/.test(src[end + 1] || '')))) return false;
    if (!silent) state.push('html_inline', '', 0).content = `<span class="math${wide ? ' block' : ''}">${esc(tex)}</span>`;
    state.pos = end + (wide ? 2 : 1);
    return true;
  });
  md.block.ruler.before('fence', 'math_block', (state, start, end, silent) => {
    const line = (n) => state.src.slice(state.bMarks[n] + state.tShift[n], state.eMarks[n]).trim();
    if (line(start) !== '$$') return false;
    let next = start + 1;
    while (next < end && line(next) !== '$$') next++;
    if (next >= end) return false;
    if (silent) return true;
    const token = state.push('html_block', '', 0);
    token.content = `<span class="math block">${esc(state.getLines(start + 1, next, 0, false).trim())}</span>`;
    token.map = [start, next + 1];
    state.line = next + 1;
    return true;
  }, { alt: ['paragraph', 'list'] });
}

let purify = null;
function sanitize(html) {
  const hit = cleaned.get(html);
  if (hit !== undefined) return hit;
  if (!purify) {
    purify = ready('purify')(window); // 单独一份，钩子不影响 HTML 预览
    purify.addHook('uponSanitizeAttribute', (node, data) => {
      if (data.attrName !== 'class') return;
      data.attrValue = data.attrValue.split(/\s+/).filter((c) => KEEP_CLASS.test(c)).join(' ');
      if (!data.attrValue) data.keepAttr = false;
    });
  }
  const safe = purify.sanitize(html, {
    USE_PROFILES: { html: true },
    FORBID_TAGS: ['style', 'form', 'input', 'button', 'select', 'textarea', 'option', 'dialog', 'audio', 'video', 'source', 'track', 'map', 'area', 'picture', 'font', 'marquee'],
    FORBID_ATTR: ['style', 'id', 'name', 'srcset', 'background', 'tabindex', 'accesskey', 'contenteditable', 'autofocus', 'popover', 'popovertarget', 'role'],
    ALLOW_DATA_ATTR: false,
    ALLOW_ARIA_ATTR: false,
    ALLOWED_URI_REGEXP: /^(?:https?:|file:|[^a-z]|[a-z+.-]+(?:[^a-z+.:-]|$))/i,
  });
  cleaned.set(html, safe);
  if (cleaned.size > 6000) for (const key of [...cleaned.keys()].slice(0, 2000)) cleaned.delete(key);
  return safe;
}

/** 解析成顶层块的 HTML 数组。每块对应页面里的一个元素。 */
function blocksOf(source) {
  const env = {};
  const tokens = parser.parse(source, env);
  const out = [];
  let start = 0, depth = 0;
  for (let i = 0; i < tokens.length; i++) {
    depth += tokens[i].nesting;
    if (depth !== 0) continue;
    const html = sanitize(parser.renderer.render(tokens.slice(start, i + 1), parser.options, env)).trim();
    if (html) out.push(html);
    start = i + 1;
  }
  return out;
}

/**
 * 把 Markdown 显示到 host 里。再次调用时只替换变了的块，
 * 前后没变的块（含已画好的图）原样保留。
 * @param ctx {scope:{projectId, base?}, live?:boolean} live 表示还在流式输出
 */
export function renderMarkdown(host, source, ctx) {
  const next = blocksOf(source);
  const prev = host.markdownBlocks || [];
  const nodes = [...host.children];
  const open = ctx.live ? next.length - 1 : -1; // 最后一块可能还没写完
  if (host.markdownOpen >= 0) prev[host.markdownOpen] = null; // 上次没写完的块要重画
  let head = 0;
  while (head < prev.length && head < next.length && prev[head] === next[head]) head++;
  let tail = 0;
  while (tail < prev.length - head && tail < next.length - head && prev[prev.length - 1 - tail] === next[next.length - 1 - tail]) tail++;
  for (let i = head; i < prev.length - tail; i++) nodes[i].remove();
  const before = nodes[prev.length - tail] || null;
  for (let i = head; i < next.length - tail; i++) host.insertBefore(build(next[i], ctx, i === open), before);
  host.markdownBlocks = next;
  host.markdownOpen = open;
}

function build(html, ctx, open) {
  const t = document.createElement('template');
  t.innerHTML = html;
  // 图片趁还在模板里就处理：模板里的内容不会加载，放进页面后再换就已经发出请求了。
  for (const img of t.content.querySelectorAll('img')) upgradeImage(img, ctx);
  let root = t.content.firstElementChild;
  if (t.content.childNodes.length !== 1 || !root) {
    root = document.createElement('div');
    root.append(t.content);
  }
  const box = document.createElement('div');
  box.append(root);
  upgrade(box, ctx, open);
  return box.firstElementChild;
}

function upgrade(box, ctx, open) {
  for (const pre of box.querySelectorAll('pre')) upgradeCode(pre, open);
  for (const el of box.querySelectorAll('.math')) upgradeMath(el);
  for (const el of box.querySelectorAll('.box.on')) el.innerHTML = icon('check');
  for (const table of box.querySelectorAll('table')) {
    const wrap = element('<div class="tbl" tabindex="-1"></div>');
    table.replaceWith(wrap);
    wrap.append(table);
  }
  linkify(box, ctx);
}

function upgradeCode(pre, open) {
  const code = pre.querySelector('code');
  const text = (code || pre).textContent.replace(/\n$/, '');
  const lang = /language-([\w+#-]+)/.exec(code?.className || '')?.[1] || '';
  if (lang === 'mermaid') { pre.replaceWith(diagram(text, { pending: open })); return; }
  const el = element(`<div class="code"><header><span>${esc(lang && lang !== 'text' ? lang : '文本')}</span><button class="icon-btn" data-do="copy-code" aria-label="复制代码" title="复制代码">${icon('copy')}</button></header><pre tabindex="0"><code>${paint(text, lang)}</code></pre></div>`);
  if (!canPaint() && lang) prepare().then(() => { el.querySelector('code').innerHTML = paint(text, lang); });
  pre.replaceWith(el);
}

function upgradeMath(el) {
  const tex = el.textContent;
  const show = (katex) => {
    el.classList.remove('wait');
    // trust 关闭：公式里不能带链接、图片和样式；出错时显示原文。
    el.innerHTML = katex.renderToString(tex, { displayMode: el.classList.contains('block'), throwOnError: false, errorColor: 'var(--fail)', trust: false, maxExpand: 500, maxSize: 20 });
  };
  if (ready('katex')) { show(ready('katex')); return; }
  el.classList.add('wait');
  load('katex').then(show, () => {});
}

/* ---------- 图片 ---------- */
function upgradeImage(img, ctx) {
  const src = img.getAttribute('src') || '';
  const alt = img.getAttribute('alt') || '';
  if (/^data:image\/(png|jpeg|gif|webp);/i.test(src)) return;
  if (/^https?:/i.test(src)) {
    // 应用不访问网络，网络图片给出链接，由用户决定是否去浏览器看。
    img.replaceWith(element(`<a class="netimg" href="${esc(src)}" data-do="url" title="${esc(src)}">${icon('image')}${esc(alt || '网络图片')}</a>`));
    return;
  }
  img.removeAttribute('src');
  const place = (entry) => {
    if (entry?.url) { img.src = entry.url; img.dataset.do = 'zoom'; }
    // 项目外的图片不自动读取，给出链接，点了再看。
    else if (entry) img.replaceWith(fileLink(entry, document.createTextNode(alt || entry.name), ctx.scope));
    else img.replaceWith(element(`<span class="gone" title="${esc(src)}">找不到图片：${esc(alt || src)}</span>`));
  };
  const path = localPath(src);
  const hit = path ? known(ctx.scope, path) : null;
  if (hit !== undefined) place(hit); else resolve(ctx.scope, path).then(place);
}

/** 链接地址 → 本地路径；不是本地路径时返回空。 */
function localPath(href) {
  let path = href.trim();
  if (/^file:/i.test(path)) path = path.replace(/^file:\/\/(localhost)?/i, '').replace(/^file:/i, '');
  else if (/^[a-z][a-z0-9+.-]*:/i.test(path) || path.startsWith('//') || path.startsWith('#')) return '';
  try { path = decodeURIComponent(path); } catch { /* 含有裸露的 %，按原文处理 */ }
  return path;
}

/* ---------- 链接与路径 ---------- */
/** 确认存在之后才调用：生成可点的文件链接。显示的文字保持原样，行号写在提示里。 */
export function fileLink(entry, inner, scope, line = 0, end = 0) {
  const where = line ? `，第 ${line}${end ? `–${end}` : ''} 行` : '';
  const a = element(`<a class="flink" href="#" data-do="file" title="${esc(entry.path + where)}">${icon(iconFor(entry.path, entry.kind))}</a>`);
  a.append(...[].concat(inner));
  Object.assign(a.dataset, { path: entry.path, kind: entry.kind, project: scope.projectId });
  if (line) Object.assign(a.dataset, { line, end });
  return a;
}

/** 给 root 里的网页链接、文件链接、行内代码和普通文字里的路径接上动作。 */
export function linkify(root, ctx) {
  for (const a of root.querySelectorAll('a')) {
    if (!a.dataset.do) upgradeLink(a, ctx);
  }
  for (const code of root.querySelectorAll('code')) {
    if (code.closest('pre, a, .label, .gone')) continue;
    const text = code.textContent.trim();
    const { path, line, end } = splitLine(text);
    if (looksLikePath(path)) whenExists(line ? [text, path] : [path], ctx, (entry, i) => code.replaceWith(fileLink(entry, code.cloneNode(true), ctx.scope, ...(line && i === 0 ? [] : [line, end]))));
  }
  const walker = document.createTreeWalker(root, NodeFilter.SHOW_TEXT, (n) => n.parentElement.closest('a, pre, code, button, .katex, .math, .label, .gone') ? NodeFilter.FILTER_REJECT : NodeFilter.FILTER_ACCEPT);
  const texts = [];
  while (walker.nextNode()) if (/[/.]/.test(walker.currentNode.data)) texts.push(walker.currentNode);
  for (const node of texts) linkText(node, ctx);
}

function upgradeLink(a, ctx) {
  const href = a.getAttribute('href') || '';
  if (/^https?:\/\//i.test(href)) {
    for (const { name } of [...a.attributes]) if (name !== 'href') a.removeAttribute(name);
    Object.assign(a, { title: href, rel: 'noopener noreferrer' });
    a.dataset.do = 'url';
    return;
  }
  const label = [...a.childNodes];
  const plain = document.createElement('span');
  plain.className = 'label';
  plain.append(...label);
  a.replaceWith(plain);
  const local = localPath(href);
  if (!local) return;
  const { path, line, end } = splitLine(local);
  whenExists(line ? [local, path] : [path], ctx, (entry, i) => plain.replaceWith(fileLink(entry, [...plain.childNodes], ctx.scope, ...(line && i === 0 ? [] : [line, end]))), () => {
    plain.className = 'gone';
    plain.title = `找不到文件：${path}`;
  });
}

/** 按顺序确认候选，第一个存在的生效。已知结果时同步完成，滚动回来不会闪。 */
function whenExists(paths, ctx, found, missing) {
  const answers = paths.map((p) => known(ctx.scope, p));
  const settle = (entries) => {
    const i = entries.findIndex(Boolean);
    if (i >= 0) found(entries[i], i); else missing?.();
  };
  if (answers[0] || answers.every((x) => x !== undefined)) settle(answers);
  else Promise.all(paths.map((p) => resolve(ctx.scope, p))).then(settle);
}

function linkText(node, ctx) {
  // 从后往前处理，前面的位置不受影响。
  for (const options of findPaths(node.data).reverse()) {
    const { start, end } = options[0];
    const part = node.splitText(start);
    part.splitText(end - start);
    whenExists(options.map((o) => o.path), ctx, (entry, i) => {
      const { line, lineEnd, start: from } = options[i];
      const link = fileLink(entry, document.createTextNode(part.data.slice(from - start)), ctx.scope, line, lineEnd);
      part.replaceWith(...(from > start ? [document.createTextNode(part.data.slice(0, from - start))] : []), link);
    });
  }
}

const URL_IN_TEXT = /https?:\/\/[^\s<>"'“”，。；！？、（）()【】「」]+/g;

/** 用户消息按原文显示，只接上网页链接和文件路径，不解析 Markdown。 */
export function renderPlain(host, text, ctx) {
  let at = 0;
  for (const m of text.matchAll(URL_IN_TEXT)) {
    host.append(text.slice(at, m.index), element(`<a href="${esc(m[0])}" data-do="url" rel="noopener noreferrer">${esc(m[0])}</a>`));
    at = m.index + m[0].length;
  }
  host.append(text.slice(at));
  linkify(host, ctx);
}
