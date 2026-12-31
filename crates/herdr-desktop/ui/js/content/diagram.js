// Mermaid 图。库在内存里算出 SVG，再当作图片显示：
// 图片里的脚本、链接和样式都不会作用到页面，图的源码可以不可信。
import { element, esc, icon } from '../lib/dom.js';
import { load } from '../lib/vendor.js';

const LIMIT = 50000;
const drawn = new Map();
let serial = 0;

function palette() {
  const css = getComputedStyle(document.documentElement);
  const v = (name) => css.getPropertyValue(name).trim();
  return {
    fontFamily: '-apple-system, PingFang SC, sans-serif', fontSize: '14px',
    background: v('--bg-main'), primaryColor: v('--bg-soft'), primaryTextColor: v('--text-1'), primaryBorderColor: v('--text-3'),
    secondaryColor: v('--bg-hover'), secondaryTextColor: v('--text-1'), tertiaryColor: v('--bg-main'), tertiaryTextColor: v('--text-1'),
    lineColor: v('--text-3'), textColor: v('--text-1'), titleColor: v('--text-1'), nodeTextColor: v('--text-1'),
    noteBkgColor: v('--wait-bg'), noteTextColor: v('--text-1'), noteBorderColor: v('--wait-line'),
    edgeLabelBackground: v('--bg-main'), clusterBkg: v('--bg-main'), clusterBorder: v('--line-strong'),
    pie1: v('--tag-blue'), pie2: v('--tag-orange'), pie3: v('--tag-pink'), pie4: v('--done'), pie5: v('--tag-none'),
    pieStrokeColor: v('--bg-main'), pieOuterStrokeColor: v('--line-strong'), pieTitleTextColor: v('--text-1'), pieLegendTextColor: v('--text-1'), pieSectionTextColor: '#ffffff',
    xyChart: {
      backgroundColor: v('--bg-main'), titleColor: v('--text-1'), plotColorPalette: `${v('--tag-blue')}, ${v('--tag-orange')}, ${v('--tag-pink')}`,
      xAxisLabelColor: v('--text-2'), xAxisTitleColor: v('--text-2'), xAxisTickColor: v('--line-strong'), xAxisLineColor: v('--line-strong'),
      yAxisLabelColor: v('--text-2'), yAxisTitleColor: v('--text-2'), yAxisTickColor: v('--line-strong'), yAxisLineColor: v('--line-strong'),
    },
  };
}

async function draw(source) {
  const theme = document.documentElement.dataset.theme;
  const key = `${theme}\n${source}`;
  if (drawn.has(key)) return drawn.get(key);
  if (source.length > LIMIT) throw new Error('图的内容太长');
  const mermaid = await load('mermaid');
  mermaid.initialize({ startOnLoad: false, securityLevel: 'strict', theme: 'base', htmlLabels: false, themeVariables: palette() });
  const { svg, width, height } = await mermaid.render(`diagram${++serial}`, source);
  const result = { url: `data:image/svg+xml;charset=utf-8,${encodeURIComponent(svg)}`, width: Math.ceil(width), height: Math.ceil(height) };
  drawn.set(key, result);
  if (drawn.size > 200) drawn.delete(drawn.keys().next().value);
  return result;
}

// 图太宽时先缩小；缩到一半左右字就看不清了，再宽就横向滚动。
const picture = (r) => `<img src="${esc(r.url)}" width="${r.width}" height="${r.height}" style="min-width:${Math.round(r.width * 0.55)}px" alt="图" data-do="zoom">`;

/** 源码 → 图的外壳。已经画过的直接带图返回，滚动回来时不会闪。 */
export function diagram(source, { pending = false } = {}) {
  const hit = drawn.get(`${document.documentElement.dataset.theme}\n${source}`);
  const el = element(`<figure class="diagram"><header><span>图</span><button class="icon-btn" data-do="diagram-source" aria-pressed="false" aria-label="查看图的源码" title="源码">${icon('code')}</button><button class="icon-btn" data-do="zoom" aria-label="放大查看" title="放大">${icon('expand')}</button></header>
    <div class="draw">${hit ? picture(hit) : pending ? '图还没写完' : '正在画图'}</div><pre tabindex="0" hidden><code>${esc(source)}</code></pre></figure>`);
  if (!hit && !pending) paint(el, source);
  return el;
}

async function paint(el, source) {
  const box = el.querySelector('.draw');
  try {
    box.innerHTML = picture(await draw(source));
  } catch (err) {
    const why = String(err?.message || err).split('\n')[0].slice(0, 160);
    box.outerHTML = `<div class="bad">这张图画不出来：${esc(why)}</div>`;
    el.querySelector('pre').hidden = false;
    el.querySelectorAll('header button').forEach((b) => b.remove());
  }
}

/** 换主题后重画页面上现有的图。 */
export function repaint(root = document) {
  for (const el of root.querySelectorAll('.diagram')) if (el.querySelector('.draw img')) paint(el, el.querySelector('pre').textContent);
}

export function toggleSource(button) {
  const el = button.closest('.diagram');
  const pre = el.querySelector('pre');
  pre.hidden = !pre.hidden;
  el.querySelector('.draw').hidden = !pre.hidden;
  button.setAttribute('aria-pressed', String(!pre.hidden));
}
