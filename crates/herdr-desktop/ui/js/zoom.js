// 放大查看：本地图、图表、历史消息里的原图。关掉就清空，原图随之释放。
import { $, element, esc, icon } from './lib/dom.js';
import { picture } from './chat/pictures.js';

let turn = 0;
let changed = () => {};

function show(child) {
  const box = $('#zoom');
  box.innerHTML = `<div class="in"></div><button class="icon-btn" data-do="zoom-close" aria-label="关闭" title="关闭">${icon('x')}</button>`;
  box.firstChild.append(child);
  if (!box.open) box.showModal();
  changed();
  return box.firstChild;
}

export function initZoom(onChange) {
  changed = onChange;
  const box = $('#zoom');
  box.addEventListener('click', (e) => { if (e.target === e.currentTarget) box.close(); });
  box.addEventListener('close', () => {
    turn++;
    for (const img of box.querySelectorAll('img')) img.removeAttribute('src');
    box.replaceChildren();
    changed();
  });
}

export function zoom(el) {
  const img = el.matches('img, canvas') ? el : el.closest('.diagram').querySelector('img');
  if (!img || (img.matches('img') && !img.src)) return;
  // 只能取一次的图片从内存里再画一张大的。
  show(img.pictureUrl ? picture(img.pictureUrl, img.getAttribute('aria-label'), { max: 2400 }).firstChild : Object.assign(new Image(), { alt: img.alt, src: img.src }));
}

/** 历史里的原图。load() 每次都换新地址，返回已经能画的图片；失败时带 {say, help}，help 是可点的按钮。 */
export async function zoomOriginal(name, load) {
  const mine = ++turn;
  const inside = show(element('<div class="now" role="status">正在取原图</div>'));
  let child;
  try {
    child = await load();
    child.alt = name;
  } catch (err) {
    child = element(`<div class="zoom-err" role="alert"><p>${esc(err.say)}</p>${err.help || ''}</div>`);
    const again = child.querySelector('[data-again]');
    if (again) again.onclick = () => zoomOriginal(name, load);
    child.addEventListener('click', (e) => { if (e.target.closest('[data-do]')) $('#zoom').close(); });
  }
  if (mine !== turn) { if (child.matches('img')) child.removeAttribute('src'); return; }
  inside.replaceChildren(child);
}
