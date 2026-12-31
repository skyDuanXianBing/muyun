// 没开 cc101 时，左栏里“以前的 cc101 会话”那一行：在找、没找到各说各的，还没找的给一个按钮。
import { esc, statusIcon } from '../lib/dom.js';
import { store } from '../store.js';
import { can } from './host.js';

const WHY = {
  docker_unavailable: 'Docker 没有启动，启动以后才能找以前的 cc101 会话',
  image_unavailable: '没有找到 cc101 用的 Docker 镜像，暂时找不了以前的会话',
  volume_unavailable: '没有找到保存 cc101 会话的 Docker 数据卷，暂时读不到以前的会话',
  unsupported: '以前的 cc101 会话要先开一个 cc101 才能看到',
  timeout: '找以前的 cc101 会话花了太久，没有找完',
  unverified: '没能核对以前的 cc101 会话，先不显示',
  unavailable: '没读到以前的 cc101 会话',
};

/** 没什么要说的就是空的。h 是这个项目的会话列表。 */
export function pastRow(projectId, h) {
  const past = store.pasts.get(projectId);
  const accounts = store.sources.filter((s) => /^cc[1-9][0-9]*$/.test(s.id));
  const label = accounts.length === 1 ? accounts[0].id : '容器版 cc';
  const row = (text, retry = '', lead = '') => `<div class="hint-row past" role="status">${lead}<span>${esc(text.replaceAll('cc101', label))}</span>${retry && `<button class="link" data-do="past-retry" data-id="${esc(projectId)}" data-key="pr-${esc(projectId)}">重试</button>`}</div>`;
  if (past?.finding) return past.slow ? row('还在找以前的 cc101 会话，比平时久', 'retry', statusIcon('running')) : row('正在找以前的 cc101 会话', '', statusIcon('running'));
  const error = past?.error || h.pastError;
  if (error) return row(WHY[error] || WHY.unavailable, error === 'unsupported' ? '' : 'retry');
  if (!h.needsWindow) return '';
  // 应用重开后自动展开的项目停在这里：找一次要启动容器，等用户点。
  if (can('cc101History')) return `<div class="hint-row past"><button class="link" data-do="past-find" data-id="${esc(projectId)}" data-key="pf-${esc(projectId)}">查看 ${esc(label)} 的旧会话</button></div>`;
  return row('以前的 cc101 会话要先开一个 cc101 才能看到，会话没有丢');
}
