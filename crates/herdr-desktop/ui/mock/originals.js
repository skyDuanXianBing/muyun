// 演示：历史消息里的原图和工具的完整输出。引用、地址、游标都是随机串，地址只能用一次。
const SEGMENT = 65536;
const encoder = new TextEncoder();

export function originalHandlers({ get, fail, wait, flags, log, patch }) {
  const refs = new Map(); // 引用 → {sessionId, messageId, blockId, kind, ...}
  const cursors = new Map();
  let serial = 0;
  let busy = 0;
  const ref = (entry) => { const id = `ref-${++serial}-${Math.random().toString(36).slice(2)}`; refs.set(id, entry); return id; };

  async function draw({ width, height, hue }) {
    const canvas = Object.assign(document.createElement('canvas'), { width, height });
    const g = canvas.getContext('2d');
    g.fillStyle = `hsl(${hue} 45% 72%)`; g.fillRect(0, 0, width, height);
    g.fillStyle = `hsl(${hue} 50% 38%)`;
    for (let i = 0; i < 6; i++) g.fillRect(width * (0.08 + i * 0.15), height * (0.85 - ((i * 37 + hue) % 60) / 100), width * 0.09, height);
    return URL.createObjectURL(await new Promise((done) => canvas.toBlob(done, 'image/png')));
  }

  async function check(p, kind, given) {
    const plan = flags.originals || {};
    await wait(plan.delay ?? 60);
    if (plan.fail) fail(plan.fail);
    if (get(p.sessionId).binding !== p.binding) fail('binding_stale');
    const it = refs.get(given);
    if (!it || it.kind !== kind || it.sessionId !== p.sessionId || it.messageId !== p.messageId || it.blockId !== p.blockId) fail('denied');
    return it;
  }

  const handlers = {
    'message.image': async (p) => {
      busy++;
      log('image', p.messageId, busy);
      try {
        const it = await check(p, 'image', p.imageRef);
        const url = await draw(it);
        setTimeout(() => URL.revokeObjectURL(url), 3000);
        return { url, mime: 'image/png', size: it.bytes };
      } finally { busy--; }
    },
    'message.output': async (p) => {
      const at = p.cursor === undefined ? 0 : cursors.get(p.cursor)?.at;
      log('output', p.messageId, at);
      const it = await check(p, 'output', p.outputRef);
      if (at === undefined || (at && cursors.get(p.cursor).ref !== p.outputRef)) fail('denied');
      if (flags.originals?.failAt !== undefined && at >= flags.originals.failAt) fail('unavailable');
      const bytes = encoder.encode(it.text);
      let end = Math.min(bytes.length, at + SEGMENT);
      while (end < bytes.length && (bytes[end] & 0xc0) === 0x80) end--;
      const next = end < bytes.length ? `cur-${++serial}` : undefined;
      if (next) cursors.set(next, { at: end, ref: p.outputRef });
      return { text: new TextDecoder().decode(bytes.slice(at, end)), totalBytes: bytes.length, ...(next ? { next } : {}) };
    },
  };

  const demo = {
    image(sessionId, messageId, { bytes = 400000, width = 1600, height = 1000, hue = (serial * 47) % 360, blockId = 'i', known = true } = {}) {
      return { id: blockId, type: 'image', name: '截图.png', imageRef: ref({ kind: 'image', sessionId, messageId, blockId, bytes, width, height, hue }), ...(known ? { originalBytes: bytes } : {}) };
    },
    call(sessionId, messageId, text, blockId = 't') {
      return { kind: 'run', target: 'python report.py --all', state: 'done', output: text.slice(0, 200), truncated: true, originalBytes: encoder.encode(text).length, outputRef: ref({ kind: 'output', sessionId, messageId, blockId, text }) };
    },
    /** 工具结果里的图片。 */
    shots(sessionId, messageId, n, more = 0, blockId = 't') {
      const images = Array.from({ length: n }, () => { const { imageRef, originalBytes } = demo.image(sessionId, messageId, { blockId }); return { imageRef, originalBytes }; });
      return { kind: 'read', target: 'chart.png', state: 'done', images, ...(more ? { moreImages: more } : {}) };
    },
    /** 一问一答 n 轮，每问带一张图。 */
    fill(sessionId, n) {
      const messages = Array.from({ length: n }, (_, i) => [
        { id: `pic-${i}`, role: 'user', state: 'done', blocks: [demo.image(sessionId, `pic-${i}`, { hue: (i * 47) % 360 }), { id: 'p', type: 'plain', text: `第 ${i + 1} 张图里的数字对吗？` }] },
        { id: `ans-${i}`, role: 'assistant', state: 'done', blocks: [{ id: 'x', type: 'text', md: `第 ${i + 1} 张核对过了，柱子的高度和表里一致。` }] },
      ]).flat();
      patch(get(sessionId), { ops: messages.map((message) => ({ op: 'upsert', message })) });
    },
    /** 重新核对过会话：旧引用全部作废，换一批新的。 */
    renew(sessionId) {
      const r = get(sessionId);
      r.binding += '+';
      for (const m of r.messages) for (const b of m.blocks) for (const x of [b, ...(b.calls || []), ...(b.calls || []).flatMap((c) => c.images || [])]) for (const k of ['imageRef', 'outputRef']) {
        if (x[k]) { const old = refs.get(x[k]); refs.delete(x[k]); x[k] = ref(old); }
      }
    },
  };
  return { handlers, demo };
}
