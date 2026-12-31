// 左栏里“项目”和“运行中”各占多高：中间的横线可拖，记的是比例，所以窗口变矮时两块一起缩。
// 最小高度写在 css/side.css，排版时由弹性布局守住，这里只在拖动时守。
import { $ } from '../lib/dom.js';
import { bindGrip } from '../lib/grip.js';
import { store } from '../store.js';

const DEFAULT = 0.4; // “运行中”默认占的比例

let share = DEFAULT;

function show() {
  $('#projectsPart').style.flexGrow = String(1 - share);
  $('#runningPart').style.flexGrow = String(share);
}

function tell() {
  const percent = Math.round(share * 100);
  $('#splitGrip').setAttribute('aria-valuenow', percent);
  $('#splitGrip').setAttribute('aria-valuetext', `运行中占 ${percent}%`);
}

export function initSplit() {
  const grip = $('#splitGrip'), box = $('#sideSplit'), above = $('#projectsPart'), below = $('#runningPart');
  const kept = Number(store.prefs.runningShare);
  share = kept > 0 && kept < 1 ? kept : DEFAULT;
  show();
  tell();
  const least = (part) => parseFloat(getComputedStyle(part).minHeight) || 0;
  bindGrip(grip, {
    win: $('#win'), toward: -1, axis: 'y',
    size: () => below.offsetHeight,
    set: (height) => {
      const all = box.clientHeight;
      share = Math.max(least(below), Math.min(height, all - least(above))) / all;
      show();
      tell();
    },
    reset: () => { share = DEFAULT; show(); tell(); },
    done: () => store.setPref({ runningShare: share === DEFAULT ? null : Math.round(share * 1e4) / 1e4 }),
  });
}
