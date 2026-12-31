// 时间、数量、大小的显示写法。
const DAY = 86400000;
const midnight = (t) => new Date(t).setHours(0, 0, 0, 0);

export function when(ms, now = Date.now()) {
  const gap = now - ms;
  if (gap < 60000) return '刚刚';
  if (gap < 3600000) return `${Math.floor(gap / 60000)} 分`;
  if (midnight(ms) === midnight(now)) return `${Math.floor(gap / 3600000)} 小时`;
  if (midnight(now) - midnight(ms) <= DAY * 1.1) return '昨天';
  const d = new Date(ms);
  const date = `${d.getMonth() + 1}/${d.getDate()}`;
  return d.getFullYear() === new Date(now).getFullYear() ? date : `${d.getFullYear()}/${date}`;
}

/** 将来的时刻：今天只写钟点，其他带日期。 */
export function resetTime(ms, now = Date.now()) {
  const d = new Date(ms);
  const clock = `${String(d.getHours()).padStart(2, '0')}:${String(d.getMinutes()).padStart(2, '0')}`;
  return midnight(ms) === midnight(now) ? `今天 ${clock} ` : `${d.getMonth() + 1} 月 ${d.getDate()} 日 ${clock} `;
}

export function seconds(n) {
  const s = Math.max(0, Math.floor(n));
  return s < 60 ? `${s} 秒` : `${Math.floor(s / 60)} 分 ${s % 60} 秒`;
}

export function size(bytes) {
  if (bytes < 1024) return `${bytes} 字节`;
  if (bytes < 1048576) return `${(bytes / 1024).toFixed(bytes < 10240 ? 1 : 0)} KB`;
  return `${(bytes / 1048576).toFixed(1)} MB`;
}

/** 12400 → 12.4K */
export const tokens = (n) => (n < 1000 ? String(n) : n < 1e6 ? `${(n / 1000).toFixed(n < 1e5 ? 1 : 0).replace(/\.0$/, '')}K` : `${(n / 1e6).toFixed(1).replace(/\.0$/, '')}M`);

export const baseName = (path) => path.replace(/\/+$/, '').split('/').pop() || path;
export const dirName = (path) => path.replace(/\/+$/, '').replace(/\/?[^/]*$/, '') || '/';
export const extension = (path) => (/\.([a-z0-9]+)$/i.exec(baseName(path))?.[1] || '').toLowerCase();
