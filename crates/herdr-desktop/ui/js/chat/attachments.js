// 附件的上限。数字都来自宿主的 capabilities.attachmentLimits，这里只负责比较和说明。
import { store } from '../store.js';
import { extension, size } from '../lib/format.js';

const FALLBACK = { maxBytes: 20 * 1048576 }; // 旧宿主不公布上限，约定里单个不超过 20 MB
const TYPES = { png: 'image/png', jpg: 'image/jpeg', jpeg: 'image/jpeg', webp: 'image/webp' };
const LABEL = { 'image/png': 'PNG', 'image/jpeg': 'JPEG', 'image/webp': 'WebP', 'application/pdf': 'PDF' };

const limits = () => store.capabilities.attachmentLimits || FALLBACK;
const big = (n) => size(n).replace('.0 ', ' ');
const names = (list) => `${list.slice(0, 3).join('、')}${list.length > 3 ? `等 ${list.length} 个文件` : ''}`;
const quote = (f) => `“${f.name}”`;
const list = (words) => (words.length > 1 ? `${words.slice(0, -1).join('、')} 和 ${words.at(-1)}` : words[0]);

/** 从新加的文件里挑出能加的。返回 {ok, say}：say 说清哪一个没加、为什么。 */
export function admit(present, files) {
  const { types, maxFiles, maxBytes, maxTotalBytes } = limits();
  const ok = [], type = [], single = [], many = [], total = [];
  let count = present.length, bytes = present.reduce((n, f) => n + (f.size || 0), 0);
  for (const f of files) {
    if (types && !types.includes(f.type || TYPES[extension(f.name)])) type.push(f);
    else if (maxBytes && f.size > maxBytes) single.push(f);
    else if (maxFiles && count >= maxFiles) many.push(f);
    else if (maxTotalBytes && bytes + (f.size || 0) > maxTotalBytes) total.push(f);
    else { ok.push(f); count++; bytes += f.size || 0; }
  }
  const say = [
    type.length && `${names(type.map(quote))}没有添加：只能发 ${list(types.map((t) => LABEL[t] || t))}${types.every((t) => t.startsWith('image/')) ? ' 图片' : ''}。`,
    single.length && `${names(single.map((f) => (big(f.size) === big(maxBytes) ? quote(f) : `${quote(f)}（${big(f.size)}）`)))}没有添加：单个最多 ${big(maxBytes)}。`,
    many.length && `${names(many.map(quote))}没有添加：一条消息最多 ${maxFiles} 个附件。`,
    total.length && `${names(total.map(quote))}没有添加：加上以后，一条消息的附件会超过 ${big(maxTotalBytes)}。`,
  ].filter(Boolean).join('');
  return { ok, say };
}

/** 草稿合并以后可能超出，发送前再看一次。 */
export function tooMany(files) {
  const { maxFiles, maxTotalBytes } = limits();
  if (maxFiles && files.length > maxFiles) return `一条消息最多 ${maxFiles} 个附件，现在有 ${files.length} 个。去掉几个再发。`;
  const bytes = files.reduce((n, f) => n + (f.size || 0), 0);
  if (maxTotalBytes && bytes > maxTotalBytes) return `附件一共 ${big(bytes)}，一条消息最多 ${big(maxTotalBytes)}。去掉几个再发。`;
  return '';
}
