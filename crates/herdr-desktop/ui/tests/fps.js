// 每帧耗时的测量，在页面里运行，Chrome 和系统 WebView 共用。只负责量，不判断。
// gap 是两帧之间的间隔，跟屏幕刷新率走；work 是这一帧里脚本、样式、布局和绘制记录一共用的时间，和刷新率无关。
globalThis.measureFps = async function measureFps(pick) {
  const frame = () => new Promise((r) => requestAnimationFrame(r));
  const pause = (ms) => new Promise((r) => setTimeout(r, ms));
  const $ = (s) => document.querySelector(s);
  const until = async (test) => { for (let i = 0; i < 400 && !test(); i++) await pause(20); if (!test()) throw new Error(`没等到：${test}`); };
  const channel = new MessageChannel();
  let after = null;
  channel.port1.onmessage = () => after?.();
  const painted = () => new Promise((r) => { after = r; channel.port2.postMessage(0); });
  const at = (list, part) => list[Math.min(list.length - 1, Math.floor(list.length * part))];

  async function run(count, step) {
    const gaps = [], work = [];
    await frame(); await frame();
    let last = await frame();
    for (let i = 0; i < count; i++) {
      const t = performance.now();
      step(i);
      await painted(); // 这个任务排在本帧绘制之后
      work.push(performance.now() - t);
      const now = await frame();
      gaps.push(now - last);
      last = now;
    }
    gaps.sort((a, b) => a - b); work.sort((a, b) => a - b);
    return { mid: at(gaps, 0.5), slow: at(gaps, 0.95), work: at(work, 0.5), work95: at(work, 0.95), max: work.at(-1) };
  }
  const pointer = (el, type, x, y) => el.dispatchEvent(new PointerEvent(type, { bubbles: true, cancelable: true, pointerId: 1, button: 0, buttons: 1, clientX: x, clientY: y }));
  const box = (el) => el.getBoundingClientRect();
  const session = async (id, text) => { demo.open(id); await until(() => $('#rows')?.textContent.includes(text)); await pause(150); };

  /** 左栏塞进 300 个会话，接近用了很久的样子。 */
  function crowd() {
    const model = [...demo.records.values()].find((r) => r.session.id === 's2');
    for (let i = 0; i < 300; i++) {
      const id = `many-${i}`;
      if (!demo.records.has(id)) demo.records.set(id, { ...model, queue: [], messages: [], session: { ...model.session, id, projectId: ['seat', 'shift', 'tide'][i % 3], title: `很久以前的会话 ${i}`, live: i < 12, state: i < 12 ? 'running' : undefined, updatedAt: Date.now() - i * 1e6 } });
    }
    demo.emit('agents.changed', { agents: [...demo.records.values()].filter((r) => r.session.live).map((r) => ({ ...r.session })) });
  }

  const SCENES = {
    空闲: async () => { await session('s3', '座位图'); return run(120, () => {}); },
    慢滚: async () => { await session('f3', '批照片'); const sc = $('#scroll'); for (let i = 0; i < 6; i++) { sc.scrollTop = 0; await pause(80); } return run(240, (i) => { sc.scrollTop += i < 120 ? 90 : -90; }); },
    快滚: async () => { await session('f3', '批照片'); const sc = $('#scroll'); return run(240, (i) => { sc.scrollTop += i < 120 ? -900 : 900; }); },
    流式: async () => {
      await session('f3', '批照片');
      $('#toEnd').click();
      const part = '先看了 `booking/services.py` 的写入部分，再补上**对应的检查**：\n\n```python\ndef can_book(user, slot):\n    return user.active_bookings(slot).count() < LIMIT\n```\n\n- 重复预约已拦下\n- 超出上限已拦下\n\n| 检查 | 结果 |\n|---|---|\n| 并发 | 通过 |\n\n';
      const id = `fps-${Math.random()}`;
      demo.patch('f3', { state: 'running', ops: [{ op: 'upsert', message: { id, role: 'assistant', state: 'streaming', blocks: [{ id: 'x', type: 'text', md: part.repeat(60) }] } }] });
      await pause(400);
      const text = part.repeat(8);
      const out = await run(300, (i) => demo.patch('f3', { ops: [{ op: 'text', messageId: id, blockId: 'x', append: text.slice(i * 5, i * 5 + 5) }] }));
      demo.patch('f3', { state: 'idle', ops: [{ op: 'remove', messageId: id }] });
      return out;
    },
    打字: async () => { await session('f3', '批照片'); const input = $('#input'); input.focus(); input.value = ''; const out = await run(160, (i) => { input.value += i % 30 === 29 ? '\n' : '字'; input.dispatchEvent(new Event('input', { bubbles: true })); }); input.value = ''; input.dispatchEvent(new Event('input', { bubbles: true })); return out; },
    左栏滚动: async () => { crowd(); await pause(300); document.querySelectorAll('#tree [data-do=more]').forEach((b) => b.click()); await pause(400); const tree = $('#tree'); return run(200, (i) => { tree.scrollTop += i < 100 ? 40 : -40; }); },
    左栏更新: async () => { crowd(); await pause(300); return run(120, (i) => demo.patch('s2', { state: i % 2 ? 'running' : 'done' })); },
    左栏拖动: async () => {
      crowd(); await pause(300);
      $('#tree').scrollTop = 0;
      const row = $('#tree .proj:not(.child) > .row'), r = box(row);
      pointer(row, 'pointerdown', r.x + 40, r.y + 10);
      const out = await run(160, (i) => pointer(document.documentElement, 'pointermove', r.x + 60, r.y + 10 + (i < 80 ? i : 160 - i) * 5));
      pointer(document.documentElement, 'pointercancel', 0, 0);
      return out;
    },
    横线拖动: async () => {
      crowd(); await pause(300);
      const grip = $('#splitGrip'), y = box(grip).y;
      grip.setPointerCapture = () => {};
      pointer(grip, 'pointerdown', 100, y);
      const out = await run(160, (i) => pointer(grip, 'pointermove', 100, y + (Math.abs(80 - i) - 80) * 3));
      grip.dispatchEvent(new PointerEvent('lostpointercapture'));
      return out;
    },
    面板拖宽: async () => {
      await session('g1', '文档写好了');
      await until(() => $('#log .flink'));
      [...document.querySelectorAll('#log .flink')].find((a) => a.textContent.includes('预约流程.md')).click();
      await until(() => $('#panel .p-md'));
      await pause(500);
      const grip = $('#grip'), x = box(grip).x;
      grip.setPointerCapture = () => {};
      pointer(grip, 'pointerdown', x, 300);
      const out = await run(160, (i) => pointer(grip, 'pointermove', x + (i < 80 ? i : 160 - i) * 3, 300));
      grip.dispatchEvent(new PointerEvent('lostpointercapture'));
      document.querySelector('[data-do=p-close]').click();
      return out;
    },
    收起左栏: async () => { await session('f3', '批照片'); const out = await run(160, (i) => { if (i % 40 === 0) $('#sideToggle').click(); }); await pause(300); return out; },
    弹层: async () => { await session('s3', '座位图'); return run(120, (i) => { if (i % 6 === 0) $('#ctlRight [data-do=ctl]')?.click(); }); },
    大改动: async () => {
      await session('s3', '座位图');
      const diff = Array.from({ length: 10000 }, (_, i) => `${i % 9 === 0 ? '-' : i % 7 === 0 ? '+' : ' '}    第 ${i} 行 return booking.filter(seat=seat, slot=${i})`).join('\n');
      demo.patch('s3', { ops: [{ op: 'upsert', message: { id: 'big', role: 'assistant', state: 'done', blocks: [{ id: 'f', type: 'files', files: [{ path: 'data/seats.py', added: 1429, removed: 1112, diff }] }] } }] });
      await until(() => $('[data-id=big] [data-do=diff]'));
      const t = performance.now();
      $('[data-id=big] [data-do=diff]').click();
      await painted();
      const open = performance.now() - t;
      const sc = $('#scroll');
      const out = await run(200, (i) => { sc.scrollTop += i < 100 ? -300 : 300; });
      demo.patch('s3', { ops: [{ op: 'remove', messageId: 'big' }] });
      return { ...out, open };
    },
  };
  const out = {};
  for (const [name, scene] of Object.entries(SCENES)) {
    if (pick && !pick.includes(name)) continue;
    try { out[name] = await scene(); } catch (err) { out[name] = { error: String(err.message || err) }; }
  }
  return out;
};
