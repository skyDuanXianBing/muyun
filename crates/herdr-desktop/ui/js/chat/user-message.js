// 用户消息里的图片和原文：认出哪条正式记录就是刚发出去的那条，沿用本地缩略图，去掉只给 agent 看的路径和说明。
// 只管数据，不碰 DOM。

// 宿主暂存目录和 cc101 图片桥里由牧云放的文件。整行只有这一个路径才算，别的路径都是用户自己写的。
const OURS = /^@?(["'`]?)(?:\/ccbt\/clipboard\/muyun-[0-9a-f]{32}|\/[^\n]{1,300}\/Library\/Caches\/local\.muyun\.desktop\/attachments\/draft-[\w-]{6,96}\/file-[\w-]{6,96})\.(?:png|jpe?g|webp)\1$/;

const images = (m) => m.blocks.filter((b) => b.type === 'image');

/** 图片数和原文；还有别的内容时返回 null，不拿来比对。 */
export function said(message) {
  const plain = message.blocks.filter((b) => b.type === 'plain');
  const count = images(message).length;
  if (plain.length > 1 || plain.length + count !== message.blocks.length) return null;
  return { images: count, text: plain[0]?.text || '' };
}

export const same = (a, b) => Boolean(a && b && a.images === b.images && a.text === b.text);

/** 本地的图片：名字和还能显示的地址。 */
export const shotsOf = (message) => images(message).map((b) => ({ name: b.name, url: b.url }));

/** 换成本地缩略图。数目对不上就不换。 */
export function useShots(message, shots) {
  const list = images(message);
  if (!shots?.length || shots.length !== list.length) return;
  message.shots = shots;
  list.forEach((b, i) => { b.name = shots[i].name || b.name; b.url = shots[i].url || b.url; });
}

/** 开头或结尾的附件路径换成图片，连同来源固定加的那句说明。没有附件的消息一个字也不动。 */
export function tidy(message, note) {
  if (message.role !== 'user') return;
  const had = images(message).length;
  let found = 0;
  for (const block of message.blocks.filter((b) => b.type === 'plain')) {
    const lines = block.text.split('\n');
    let paths = 0, noted = false;
    const trim = (at, take) => {
      for (;;) {
        const line = lines.at(at)?.trim();
        if (line && OURS.test(line)) paths++;
        else if (note && !noted && line === note && (paths || had || lines.some((l) => OURS.test(l.trim())))) noted = true;
        else return;
        lines[take]();
      }
    };
    trim(0, 'shift');
    trim(-1, 'pop');
    if (paths || noted) block.text = lines.join('\n');
    found += paths;
  }
  if (!found && !had) return;
  const extra = Array.from({ length: Math.max(0, found - had) }, (_, i) => ({ id: `file-${i}`, type: 'image' }));
  message.blocks = [...extra, ...message.blocks.filter((b) => b.type !== 'plain' || b.text)];
}
