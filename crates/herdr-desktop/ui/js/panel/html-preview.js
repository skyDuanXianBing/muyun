// HTML 预览：先清洗，再放进不允许脚本的隔离框。
//
// 三道限制同时存在：清洗掉脚本和会跳转、提交的元素；框本身禁止脚本；
// 框内文档带自己的内容安全策略，不能联网。allow-same-origin 只为了记住滚动位置。
import { element } from '../lib/dom.js';
import { call } from '../bridge/index.js';
import { dirName } from '../lib/format.js';
import { load } from '../lib/vendor.js';
import { resolve } from '../content/resolver.js';

const POLICY = "default-src 'none'; style-src 'unsafe-inline'; img-src data: blob: app-file:; font-src data:";
/** 样式里只留内嵌的图片，其他地址和 @import 都去掉。 */
const localCss = (css) => css.replace(/@import[^;]*;?/gi, '').replace(/url\(\s*(?!['"]?data:image\/)[^)]*\)/gi, 'none');
const REMOTE = /^(?:[a-z][a-z0-9+.-]*:|\/\/)/i;

export async function htmlPreview(text, ctx) {
  const purify = (await load('purify'))(window);
  const clean = purify.sanitize(text, {
    WHOLE_DOCUMENT: true,
    RETURN_DOM: true,
    ADD_TAGS: ['link'],
    ADD_ATTR: ['media'],
    FORBID_TAGS: ['form', 'base', 'iframe', 'frame', 'object', 'embed', 'audio', 'video', 'dialog'],
    FORBID_ATTR: ['srcset', 'action', 'formaction', 'ping'],
  });
  const doc = clean.ownerDocument.implementation.createHTMLDocument('');
  doc.replaceChild(doc.importNode(clean, true), doc.documentElement);
  if (!doc.head) doc.documentElement.prepend(doc.createElement('head'));

  await Promise.all([...doc.querySelectorAll('link')].map(async (link) => {
    const href = link.getAttribute('href') || '';
    const css = link.rel === 'stylesheet' && !REMOTE.test(href) ? await siblingStyle(href, ctx) : null;
    if (css === null) { link.remove(); return; }
    link.replaceWith(Object.assign(doc.createElement('style'), { textContent: css }));
  }));
  await Promise.all([...doc.querySelectorAll('img')].map(async (img) => {
    const src = img.getAttribute('src') || '';
    if (/^data:image\//i.test(src)) return;
    const entry = src && !REMOTE.test(src) ? await resolve(ctx.scope, decode(src)) : null;
    if (entry?.url) img.setAttribute('src', entry.url); else img.removeAttribute('src');
  }));
  for (const style of doc.querySelectorAll('style')) style.textContent = localCss(style.textContent);
  for (const el of doc.querySelectorAll('[style]')) el.setAttribute('style', localCss(el.getAttribute('style')));
  for (const a of doc.querySelectorAll('[href]')) {
    const href = a.getAttribute('href');
    if (href.startsWith('#')) continue;
    a.removeAttribute('href'); // 预览里不跳转，地址放进提示
    a.setAttribute('title', href);
  }
  const meta = doc.createElement('meta');
  meta.httpEquiv = 'Content-Security-Policy';
  meta.content = POLICY;
  doc.head.prepend(meta);

  const frame = element('<iframe class="p-frame" sandbox="allow-same-origin" referrerpolicy="no-referrer" title="网页预览"></iframe>');
  frame.srcdoc = `<!DOCTYPE html>${doc.documentElement.outerHTML}`;
  return frame;
}

const decode = (path) => { try { return decodeURIComponent(path.replace(/[?#].*$/, '')); } catch { return path; } };

/** 只读网页所在文件夹里的样式文件。 */
async function siblingStyle(href, ctx) {
  const entry = await resolve(ctx.scope, decode(href));
  if (!entry || !entry.path.endsWith('.css') || !entry.path.startsWith(`${dirName(ctx.path)}/`)) return null;
  try { return (await call('files.read', { path: entry.path })).text ?? null; } catch { return null; }
}
