// 各类文件的预览。每个 viewer 返回 {el, update?, position?, restore?}。
import { element, esc } from '../lib/dom.js';
import { dirName, extension, size } from '../lib/format.js';
import { canPaint, paint, prepare, splitLines } from '../content/highlight.js';
import { prepareMarkdown, renderMarkdown } from '../content/markdown.js';
import { csvTable } from './csv.js';
import { htmlPreview } from './html-preview.js';

const PART = 200;

const scroller = (label) => element(`<div class="p-view" tabindex="0" role="region" aria-label="${esc(label)}"></div>`);
const contextOf = (file) => ({ path: file.path, scope: { projectId: file.projectId, base: dirName(file.path) } });

export async function createViewer(view, file) {
  return VIEWERS[view](file);
}

const VIEWERS = {
  async markdown(file) {
    await prepareMarkdown();
    const view = scroller('文件内容');
    const host = view.appendChild(element('<article class="md p-md"></article>'));
    renderMarkdown(host, file.data.text, contextOf(file));
    return {
      el: view,
      async update(next) {
        // 记住现在看到的那一段，更新后让它留在原处。
        const top = view.getBoundingClientRect().top;
        const seen = [...host.children].filter((n) => n.getBoundingClientRect().bottom > top).slice(0, 40).map((n) => [n, n.getBoundingClientRect().top]);
        renderMarkdown(host, next.data.text, contextOf(next));
        const keep = seen.find(([n]) => n.isConnected);
        if (keep && view.scrollTop > 0) view.scrollTop += keep[0].getBoundingClientRect().top - keep[1];
      },
    };
  },

  async code(file) {
    const view = scroller('文件源码');
    let lines = [];
    let lineHeight = 0;
    const draw = (data) => {
      const text = data.text.replace(/\r\n?/g, '\n');
      const raw = text.split('\n');
      const html = splitLines(paint(text, extension(file.path) || 'text'));
      const widest = raw.reduce((n, l) => Math.max(n, l.length + (l.match(/[\u1100-\uffff]/g)?.length || 0)), 0);
      let out = '';
      for (let i = 0; i < raw.length; i += PART) {
        const n = Math.min(PART, raw.length - i);
        out += `<div class="part" style="--part-h:calc(${n} * var(--lh-code))"><pre class="no" aria-hidden="true">${Array.from({ length: n }, (_, k) => i + k + 1).join('\n')}</pre><pre class="tx"><code>${html.slice(i, i + n).join('\n')}</code></pre></div>`;
      }
      const src = element(`<div class="source" style="--digits:${String(raw.length).length};min-width:calc(${Math.min(widest, 4000)}ch + var(--digits) * 1ch + 60px)"></div>`);
      src.innerHTML = out;
      view.replaceChildren(src);
      lines = raw;
    };
    const measure = () => { lineHeight ||= parseFloat(getComputedStyle(view.firstChild).lineHeight); return lineHeight; };
    const pad = () => parseFloat(getComputedStyle(view.firstChild).paddingTop);
    view.addEventListener('scroll', () => view.classList.toggle('shifted', view.scrollLeft > 0), { passive: true });
    draw(file.data);
    if (!canPaint()) prepare().then(() => { const { scrollTop, scrollLeft } = view; const mark = view.querySelector('.hit'); draw(file.data); if (mark) view.firstChild.prepend(mark); view.scrollTo(scrollLeft, scrollTop); }, () => {});
    return {
      el: view,
      /** 定位到某一行（或一段），放在画面上方三分之一处。 */
      locate(line, end) {
        const from = Math.min(line, lines.length), to = Math.min(Math.max(end || line, from), lines.length);
        view.querySelector('.hit')?.remove();
        const top = pad() + (from - 1) * measure();
        view.firstChild.prepend(element(`<div class="hit" style="top:${top}px;height:${(to - from + 1) * measure()}px"></div>`));
        view.scrollTop = Math.max(0, top - view.clientHeight / 3);
      },
      update(next) {
        const old = lines, { scrollTop, scrollLeft } = view;
        const row = Math.floor(Math.max(0, scrollTop - pad()) / measure());
        file = next;
        draw(next.data);
        // 前面有增删时跟着平移，让正在看的那几行留在原处。
        let head = 0;
        while (head < old.length && head < lines.length && old[head] === lines[head]) head++;
        let tail = 0;
        while (tail < old.length - head && tail < lines.length - head && old[old.length - 1 - tail] === lines[lines.length - 1 - tail]) tail++;
        const shift = row >= old.length - tail ? lines.length - old.length : 0;
        view.scrollTo(scrollLeft, scrollTop + shift * measure());
      },
    };
  },

  async table(file) {
    const view = scroller('表格');
    const comma = extension(file.path) === 'tsv' ? '\t' : ',';
    const draw = (data) => view.replaceChildren(csvTable(data.text, comma));
    draw(file.data);
    return { el: view, update(next) { const { scrollTop, scrollLeft } = view; draw(next.data); view.scrollTo(scrollLeft, scrollTop); } };
  },

  async image(file) {
    const view = scroller('图片');
    const draw = (data) => {
      const img = Object.assign(new Image(), { alt: data.name, src: data.url });
      img.dataset.do = 'zoom';
      const box = element('<div class="p-pic"></div>');
      box.append(img);
      view.replaceChildren(box);
    };
    draw(file.data);
    return { el: view, update: (next) => draw(next.data) };
  },

  async html(file) {
    const el = element('<div class="p-view"></div>');
    el.append(await htmlPreview(file.data.text, contextOf(file)));
    return {
      el,
      async update(next) {
        const old = el.firstChild;
        const top = old.contentDocument?.scrollingElement?.scrollTop || 0;
        const frame = await htmlPreview(next.data.text, contextOf(next));
        frame.addEventListener('load', () => { frame.contentDocument?.scrollingElement?.scrollTo(0, top); old.remove(); }, { once: true });
        el.prepend(frame);
      },
    };
  },

  // PDF 由系统 WebView 显示，读不到翻到了第几页，所以更新时先问一声再重读。
  async pdf(file) {
    const el = element(`<div class="p-view"><iframe class="p-frame" title="${esc(file.data.name)}" src="${esc(file.data.url)}"></iframe></div>`);
    return { el, manual: true, update(next) { el.firstChild.src = next.data.url; } };
  },

  async other(file) {
    return { el: element(`<div class="p-view">${stateHtml('这种文件不能在这里预览', `${esc(file.data.name)}，${size(file.data.size)}。`)}</div>`) };
  },
};

export const stateHtml = (title, text, { external = true, retry = false } = {}) =>
  `<div class="p-state" role="status"><h2>${title}</h2><p>${text}</p><div class="do">${retry ? '<button class="btn primary" data-do="p-reload">重试</button>' : ''}${external ? `<button class="btn${retry ? '' : ' primary'}" data-do="p-external">用默认应用打开</button><button class="btn" data-do="p-reveal">在访达中显示</button>` : ''}</div></div>`;
