// CSV / TSV 解析与表格预览。
import { element, esc } from '../lib/dom.js';

const SHOW = 2000;
const NUMBER = /^-?[\d,]*\.?\d+%?$/;

export function parseCsv(text, comma = ',') {
  const rows = [];
  let row = [], cell = '', quoted = false;
  for (let i = 0; i < text.length; i++) {
    const c = text[i];
    if (quoted) {
      if (c !== '"') cell += c;
      else if (text[i + 1] === '"') { cell += '"'; i++; } else quoted = false;
    } else if (c === '"' && !cell) quoted = true;
    else if (c === comma) { row.push(cell); cell = ''; }
    else if (c === '\n') { row.push(cell.replace(/\r$/, '')); rows.push(row); row = []; cell = ''; }
    else cell += c;
  }
  if (cell || row.length) { row.push(cell); rows.push(row); }
  return rows;
}

export function csvTable(text, comma) {
  const [head = [], ...rows] = parseCsv(text.replace(/^\uFEFF/, ''), comma);
  if (!head.length) return element('<div class="p-state"><h2>空文件</h2><p>这个表格里没有内容。</p></div>');
  const shown = rows.slice(0, SHOW);
  const num = head.map((_, i) => shown.length > 0 && shown.every((r) => !r[i] || NUMBER.test(r[i])) && shown.some((r) => r[i]));
  const cells = (r, tag) => head.map((_, i) => `<${tag}${num[i] ? ' class="num"' : ''} title="${esc(r[i])}">${esc(r[i])}</${tag}>`).join('');
  return element(`<div class="p-table"><table><thead><tr>${cells(head, 'th')}</tr></thead><tbody>${shown.map((r) => `<tr>${cells(r, 'td')}</tr>`).join('')}</tbody></table>
    ${rows.length > SHOW ? `<div class="rest">共 ${rows.length} 行，这里显示前 ${SHOW} 行。完整内容请用默认应用打开。</div>` : ''}</div>`);
}
