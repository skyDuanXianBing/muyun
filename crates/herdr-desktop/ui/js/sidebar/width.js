// 左栏宽度：可拖动，记住上次的；窗口变窄时先让出地方给聊天区，变宽后恢复。
import { $ } from '../lib/dom.js';
import { bindGrip } from '../lib/grip.js';
import { store } from '../store.js';

const MIN = 220, MAX = 440, MAIN_MIN = 420;

let want = 0; // 用户拖出来的宽度，0 是默认

function show(width) {
  const side = $('#side'), panel = $('#panel');
  const value = width ? `${width}px` : '';
  // 拖动中的每一像素只改侧栏自己的尺寸，不把变量传给几百行后代。
  // 松手后仍用原来的宽度变量，收起偏移、窄窗及最大化面板都读最终值。
  const moving = $('#sideGrip').classList.contains('on');
  side.style.flexBasis = moving ? value : '';
  if (!moving) side.style.setProperty('--side-now', value);
  panel.style.setProperty('--side-now', value);
}

/** 右侧面板并排放着时也要给它留位置，免得拖左栏把它挤成浮层。 */
function room() {
  const win = $('#win'), panel = $('#panel');
  const beside = !panel.hidden && !win.matches('.panel-over, .panel-max') ? panel.offsetWidth : 0;
  return win.clientWidth - MAIN_MIN - beside;
}
const clamp = (width, space) => Math.round(Math.max(MIN, Math.min(width, MAX, space)));

/** 按记住的宽度和现在的窗口重新摆一次。 */
export function layoutSide() {
  want = Number(store.prefs.sidebarWidth) || 0;
  show(want && clamp(want, $('#win').clientWidth - MAIN_MIN));
  $('#sideGrip').setAttribute('aria-valuenow', $('#side').offsetWidth);
  const tree = $('#tree'), style = getComputedStyle(tree);
  narrow(tree, tree.clientWidth - parseFloat(style.paddingLeft) - parseFloat(style.paddingRight));
}

function narrow(tree, width) {
  tree.classList.toggle('narrow', width <= 234);
}

export function initSideWidth(onChange) {
  const grip = $('#sideGrip');
  // 等同原来的容器内容宽度阈值，只有跨过分界才让整棵树重新算样式。
  const tree = $('#tree');
  new ResizeObserver(([entry]) => narrow(tree, entry.contentRect.width)).observe(tree);
  grip.setAttribute('aria-valuemin', MIN);
  grip.setAttribute('aria-valuemax', MAX);
  const after = () => { grip.setAttribute('aria-valuenow', $('#side').offsetWidth); onChange(); };
  bindGrip(grip, {
    win: $('#win'), toward: 1,
    size: () => $('#side').offsetWidth,
    set: (width) => { want = clamp(width, room()); show(want); after(); },
    reset: () => { want = 0; show(0); after(); },
    done: () => {
      if ($('#side').style.flexBasis) show(want);
      store.setPref({ sidebarWidth: want || null });
    },
  });
  layoutSide();
  addEventListener('resize', layoutSide); // 要早于右侧面板的，它按左栏现在的宽度算
}
