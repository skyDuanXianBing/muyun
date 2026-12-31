// 消息和草稿里的图片。宿主给的 app-file: 地址只能取一次，
// 所以第一次取到后把图留在内存里，之后每次显示都从它画出来，不再请求。
import { element, esc, icon } from '../lib/dom.js';

const KEEP = 60;
const kept = new Map(); // 地址 → 已取到（或正在取）的图片

function source(url) {
  const image = kept.get(url) || Object.assign(new Image(), { src: url });
  kept.delete(url);
  kept.set(url, image);
  if (kept.size > KEEP) kept.delete(kept.keys().next().value);
  return image;
}

/** 能给人看的名字。路径和暂存时的随机名不显示。 */
export const pictureName = (name) => (!name || /[/\\]/.test(name) || /^(?:muyun|file)-[\w-]{6,}\.\w+$/.test(name) ? '图片' : name);

export const nameTag = (name) => element(`<span class="fname">${icon('read')}<span class="cut">${esc(name)}</span></span>`);

/** 返回一个图片元素；取不到时自己换成文件名，不留破图。max 是长边的像素上限。 */
export function picture(url, name, { max = 720 } = {}) {
  const once = url.startsWith('app-file:');
  const image = once ? source(url) : Object.assign(new Image(), { src: url });
  const shown = once ? document.createElement('canvas') : image;
  if (once) { shown.setAttribute('role', 'img'); shown.setAttribute('aria-label', name); shown.pictureUrl = url; } else image.alt = name;
  const box = element('<span class="shot"></span>');
  box.append(shown);
  const draw = () => {
    if (!once) return;
    const k = Math.min(1, max / Math.max(image.naturalWidth, image.naturalHeight));
    shown.width = Math.round(image.naturalWidth * k);
    shown.height = Math.round(image.naturalHeight * k);
    shown.getContext('2d').drawImage(image, 0, 0, shown.width, shown.height);
  };
  const lost = () => { if (once) kept.delete(url); box.className = 'shot lost'; box.replaceChildren(nameTag(name)); };
  if (image.complete && image.naturalWidth) draw();
  else { image.addEventListener('load', draw, { once: true }); image.addEventListener('error', lost, { once: true }); }
  return box;
}
