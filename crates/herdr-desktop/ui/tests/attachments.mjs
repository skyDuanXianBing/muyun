// 带附件的消息：回显只显示一份、缩略图沿用、上限说明。由 run.mjs 载入。
import assert from 'node:assert/strict';

const PNG = 'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==';

// 像真实宿主那样：发送后只回 written，正式记录稍后另来，不带 clientId。
function recordHost() {
  const row = { id: 'one', title: '测试', source: 'pi', projectId: 'p', live: true, state: 'idle', updatedAt: 1 };
  const image = { type: 'image' };
  Object.assign(window, { sent: [], seq: 0, picked: [], refuse: '', history_: [{ id: 'h0', role: 'user', state: 'done', blocks: [{ id: 'p', type: 'plain', text: '看图' }] }] });
  /** 来一条正式记录。 */
  window.land = (id, images, text, extra = {}) => {
    const message = { id, role: 'user', state: 'done', blocks: [...Array.from({ length: images }, (_, i) => ({ id: `i${i}`, ...image })), ...(text ? [{ id: 'p', type: 'plain', text }] : [])], ...extra };
    const at = window.history_.findIndex((m) => m.id === id);
    if (at < 0) window.history_.push(message); else window.history_[at] = message;
    window.push({ ops: [{ op: 'upsert', message: JSON.parse(JSON.stringify(message)) }] });
  };

  window.push = (change) => window.hostReceive([{ event: 'session.patch', data: { sessionId: 'one', binding: 'b', seq: ++window.seq, ...change } }]);
  let files = 0;
  window.webkit = { messageHandlers: { host: { async postMessage({ method, params }) {
    const ok = (result) => ({ ok: true, result });
    if (method === 'app.init') return ok({ prefs: { lastSession: 'one' }, sources: [{ id: 'pi', name: 'Pi', attachmentNote: '请先用 read 工具看这些图片。' }, { id: 'codex', name: 'Codex' }, { id: 'cc101', name: 'cc101' }], tags: [{ id: 't', name: '测试', color: '#778899' }], projects: [{ id: 'p', name: '测试', tagId: 't', path: '/tmp' }], agents: [row],
      capabilities: { submit: true, create: true, newControls: true, attachments: true, attachmentLimits: { types: ['image/png', 'image/jpeg', 'image/webp'], maxFiles: 4, maxBytes: 2048, maxTotalBytes: 5120 } } });
    if (method === 'session.open' && window.fresh && params.sessionId !== 'one') {
      window.reads.push(params.sessionId);
      if (params.sessionId !== 'final' || window.reads.length === 1 || window.noRecord) return { ok: false, error: { code: 'not_found' } };
      const messages = window.reads.length === 2 ? [] : [
        { id: 'sent', role: 'user', state: 'done', blocks: [{ id: 'p', type: 'plain', text: '首条不能消失' }] },
        { id: 'reply', role: 'assistant', state: 'done', blocks: [{ id: 'r', type: 'text', md: '已经收到' }] },
      ];
      return ok({ session: window.finalRow, binding: 'final-read', seq: 0, messages });
    }
    if (method === 'session.open' && params.sessionId === 'tmp-first') return { ok: false, error: { code: 'first_message' } };
    if (method === 'session.open') return ok({ session: row, binding: 'b', seq: window.seq, messages: JSON.parse(JSON.stringify(window.history_)), controls: { can: { attach: true, queue: true } } });
    if (method === 'source.controls') return ok({ can: { attach: true } });
    if (method === 'session.create') {
      (window.attempts ||= []).push(params);
      if (window.fresh) {
        window.reads = [];
        const temp = { ...row, id: 'tmp-first', source: params.source, provisional: true };
        const old = { ...temp, id: 'stale', provisional: false };
        window.finalRow = { ...old, id: 'final' };
        const list = (current) => window.hostReceive([{ event: 'agents.changed', data: { agents: [current] } }]);
        const rename = (session) => {
          window.hostReceive([{ event: 'session.renamed', data: { from: temp.id, session } }]);
          list(session);
        };
        list(temp); rename(old); list(temp);
        window.boundNow = () => rename(window.finalRow);
        if (window.early) window.boundNow();
        return ok({ session: temp, starting: true });
      }
      return new Promise((resolve) => { window.failCreate = (code, extra) => resolve({ ok: false, error: { code, ...extra } }); });
    }
    if (method === 'session.cancelCreate') {
      (window.cancels ||= []).push(params.clientId);
      if (!window.submitting) window.failCreate('start_cancelled');
      return ok({});
    }
    if (method === 'attachments.add') { files++; return window.refuse ? { ok: false, error: { code: window.refuse } } : ok({ id: `f${files}`, name: params.name, size: 70 }); }
    if (method === 'attachments.pick') return ok({ files: window.picked });
    if (method === 'attachments.discard') { (window.discarded ||= []).push(...params.ids); return ok({}); }
    if (method === 'session.send') { window.sent.push(params); if (window.rejectSend) return { ok: false, error: { code: window.rejectSend } }; return ok(params.delivery ? { status: 'queued', delivery: params.delivery } : { status: 'written' }); }
    if (method === 'history.list') return ok({ items: [] });
    return ok({});
  } } } };
}

export function attachmentCases(test) {
  const options = { init: [recordHost, PNG] };
  const count = (page, n) => page.waitForFunction((k) => document.querySelectorAll('#rows .msg.user').length === k, n);
  const paste = (page, list) => page.evaluate(([files, png]) => {
    const dt = new DataTransfer();
    for (const [name, type = 'image/png', bytes = 0] of files) dt.items.add(new File([Uint8Array.from(atob(png), (c) => c.charCodeAt(0)), new Uint8Array(bytes)], name, { type }));
    document.querySelector('#input').dispatchEvent(new ClipboardEvent('paste', { clipboardData: dt, bubbles: true, cancelable: true }));
  }, [list, PNG]);
  const send = async (page, images, text) => {
    const before = await page.evaluate(() => sent.length);
    if (images) { await paste(page, Array.from({ length: images }, (_, i) => [`图${i + 1}.png`])); await page.waitForFunction((n) => document.querySelectorAll('.thumb').length === n && !document.querySelector('.thumb.loading'), images); }
    if (text) await page.fill('#input', text);
    await page.press('#input', 'Enter');
    await page.waitForFunction((n) => sent.length === n + 1 && !document.querySelector('#send[aria-busy=true]'), before);
  };
  const land = (page, ...args) => page.evaluate((a) => window.land(...a), args);

  for (const src of ['codex', 'pi', 'cc101']) test(`首发重读：${src} 临时→正式→临时→正式，旧编号作废，一次发送`, async ({ page }) => {
    await page.click('#newBtn');
    await page.click(`[data-do=pick-source][data-id=${src}]`);
    await page.evaluate((early) => { window.fresh = true; window.early = early; }, src === 'cc101');
    await page.fill('#input', '首条不能消失');
    await page.click('#send');
    const sent = page.locator('#rows .msg.user', { hasText: '首条不能消失' });
    await sent.waitFor();
    if (src !== 'cc101') {
      assert.deepEqual(await page.evaluate(() => reads), []);
      await page.evaluate(() => boundNow());
    }
    await page.getByText('正在读取会话记录', { exact: true }).waitFor();
    assert.equal(await sent.count(), 1);
    await page.locator('#rows .msg', { hasText: '已经收到' }).waitFor();
    await page.locator('#input:enabled').waitFor();
    assert.equal(await sent.count(), 1);
    assert.equal(await page.locator('.err').count(), 0);
    assert.deepEqual(await page.evaluate(() => [attempts.length, sent.length, reads]), [1, 0, ['final', 'final', 'final']]);
  }, options);

  test('首发重读：超时仍保留已交给终端的消息，手动只读恢复', async ({ page }) => {
    await page.click('#newBtn');
    await page.evaluate(async () => {
      window.fresh = window.early = window.noRecord = true;
      (await import('app/js/chat/transcript.js')).WAIT.bind = 100;
    });
    await page.fill('#input', '首条不能消失');
    await page.click('#send');
    await page.getByText(/请勿重复发送/).waitFor();
    assert.equal(await page.locator('#rows .msg.user').count(), 1);
    assert.equal(await page.locator('#input:enabled').count(), 0);
    await page.evaluate(async () => {
      window.noRecord = false;
      (await import('app/js/chat/transcript.js')).WAIT.bind = 8000;
    });
    await page.getByRole('button', { name: '重新读取', exact: true }).click();
    await page.locator('#rows .msg', { hasText: '已经收到' }).waitFor();
    assert.deepEqual(await page.evaluate(() => [attempts.length, sent.length]), [1, 0]);
  }, options);

  test('首句带图：离开撤销原点击，回执不明保留图文、不自动再发', async ({ page }) => {
    await count(page, 1);
    await page.click('#newBtn');
    await page.locator('.start #input:enabled').waitFor();
    await paste(page, [['测试.png']]);
    await page.locator('.thumb:not(.loading)').waitFor();
    await page.fill('#input', '请看图');
    await page.click('#send');
    await page.waitForFunction(() => window.attempts?.length === 1);
    await page.click('.agent[data-id=one]');
    await page.waitForFunction(() => window.cancels?.length === 1);
    await page.click('#newBtn');
    await page.locator('.start #input:enabled').waitFor();
    assert.equal(await page.inputValue('#input'), '请看图');
    await page.locator('.thumb').waitFor();
    await page.click('#send');
    await page.waitForFunction(() => window.attempts.length === 2);
    await page.evaluate(() => failCreate('start_unknown'));
    await page.getByText(/请先到终端核对/).waitFor();
    assert.equal(await page.inputValue('#input'), '请看图');
    await page.locator('.thumb').waitFor();
    const { attempts, cancels, sent } = await page.evaluate(() => ({ attempts, cancels, sent }));
    assert.equal(attempts.length, 2);
    assert.deepEqual(cancels, [attempts[0].clientId]);
    assert.notEqual(attempts[0].clientId, attempts[1].clientId);
    assert.deepEqual(attempts.map((a) => a.attachments), [['f1'], ['f1']]);
    assert.equal(sent.length, 0);
  }, options);

  test('图片拒绝：denied 按本次发送区分图文与纯文字，图文都保留', async ({ page }) => {
    await count(page, 1);
    await page.evaluate(() => { window.rejectSend = 'denied'; });
    await send(page, 0, '原文');
    await page.getByText(/不超过 64 KiB/).waitFor();
    await send(page, 1, '这张图');
    await page.getByText('后台读不到这张图片，消息没有发送。').waitFor();
    assert.doesNotMatch(await page.innerText('#dockNote'), /64 KiB/);
    assert.equal(await page.inputValue('#input'), '这张图');
    assert.equal(await page.locator('.thumb').count(), 1);
    await page.click('#newBtn');
    await page.locator('.start #input:enabled').waitFor();
    await paste(page, [['首图.png']]);
    await page.locator('.thumb:not(.loading)').waitFor();
    await page.click('#send');
    await page.waitForFunction(() => window.attempts?.length === 1);
    await page.evaluate(() => failCreate('denied'));
    await page.getByText('后台读不到这张图片，消息没有发送。').waitFor();
    assert.equal(await page.locator('.thumb').count(), 1);
  }, options);

  test('首句带图：只有完整图文仍在同一终端才移交草稿', async ({ page }) => {
    await page.click('#newBtn');
    await page.click('[data-do=pick-source][data-id=codex]');
    await paste(page, [['首图.png']]);
    await page.locator('.thumb:not(.loading)').waitFor();
    await page.fill('#input', '核实输入框');
    const attempt = async (n, present, verified) => {
      await page.click('#send');
      await page.waitForFunction((total) => window.attempts?.length === total, n);
      await page.evaluate(([live, proof]) => {
        const first = { id: 'tmp-first', live: true, provisional: true, source: 'codex', projectId: 'p', title: '刚打开', state: 'idle', updatedAt: 2 };
        window.hostReceive([{ event: 'agents.changed', data: { agents: live ? [first] : [] } }]);
        failCreate('attachment_failed', { terminalSessionId: first.id, residue: true, ...(proof ? { reason: 'first_draft_verified' } : {}) });
      }, [present, verified]);
    };
    await attempt(1, true, false);
    await page.getByText(/先到“运行中”核对/).waitFor();
    assert.equal(await page.inputValue('#input'), '核实输入框');
    await attempt(2, false, true);
    await page.getByText(/先到“运行中”核对/).waitFor();
    assert.equal(await page.locator('.thumb').count(), 1);
    await attempt(3, true, true);
    await page.getByText('内容在终端输入框里，还没发送').waitFor();
    await page.locator('#body [data-do=view][data-id=term]').waitFor();
    assert.equal(await page.locator('.msg.user').count(), 0);
    await page.click('#newBtn');
    await page.locator('.start #input:enabled').waitFor();
    assert.equal(await page.inputValue('#input'), '');
    assert.equal(await page.locator('.thumb').count(), 0);
    assert.deepEqual(await page.evaluate(() => [attempts.length, sent.length, window.cancels?.length || 0]), [3, 0, 0]);
  }, options);

  test('首句带图：已切走时迟到的终端证据不抢焦点也不删稿', async ({ page }) => {
    await page.click('#newBtn');
    await page.click('[data-do=pick-source][data-id=codex]');
    await paste(page, [['保留.png']]);
    await page.locator('.thumb:not(.loading)').waitFor();
    await page.fill('#input', '离开时保留');
    await page.evaluate(() => { window.submitting = true; });
    await page.click('#send');
    await page.waitForFunction(() => window.attempts?.length === 1);
    await page.click('.agent[data-id=one]');
    await page.waitForFunction(() => window.cancels?.length === 1);
    await page.evaluate(() => {
      const first = { id: 'tmp-first', live: true, provisional: true, source: 'codex', projectId: 'p', title: '刚打开', state: 'idle', updatedAt: 2 };
      window.hostReceive([{ event: 'agents.changed', data: { agents: [first] } }]);
      failCreate('attachment_failed', { terminalSessionId: first.id, residue: true, reason: 'first_draft_verified' });
    });
    await page.locator('#rows .msg', { hasText: '看图' }).waitFor();
    await page.click('#newBtn');
    await page.getByText(/先到“运行中”核对/).waitFor();
    assert.equal(await page.inputValue('#input'), '离开时保留');
    assert.equal(await page.locator('.thumb').count(), 1);
    assert.deepEqual(await page.evaluate(() => [attempts.length, sent.length]), [1, 0]);
  }, options);

  /** 这里只看回显怎么对上，假宿主从不说自己在运行：不等它开始。 */
  const noTurn = (page) => page.evaluate(async () => { (await import('app/js/chat/transcript.js')).WAIT.turn = 0; });

  test('图片 1：发出去的和正式记录合成一条，缩略图不闪', async ({ page, shot }) => {
    await count(page, 1);
    await noTurn(page);
    const long = `${'这张图里第三列对不上。\n'.repeat(60)}请改一下`;
    for (const [i, [images, text]] of [[2, '两张图比一下'], [1, ''], [0, '只有文字'], [3, long]].entries()) {
      await send(page, images, text);
      const rows = i < 3 ? i + 2 : null; // 长消息会把前面的行挤出渲染范围，不能再按行数算
      if (rows) await count(page, rows); else await page.locator('#rows .msg[data-id^=local]').waitFor();
      // 换成正式记录的那一帧里图就在，不先空一下。
      const steady = await page.evaluate(async ([id, n, t]) => {
        window.land(id, n, t);
        const shots = [...document.querySelectorAll(`#rows .msg[data-id="${id}"] .shot :is(img, canvas)`)];
        return { n: shots.length, ready: shots.every((x) => (x.matches('canvas') ? x.width > 0 : x.complete && x.naturalWidth > 0)) };
      }, [`u${i}`, images, text]);
      assert.deepEqual(steady, { n: images, ready: true }, `第 ${i + 1} 条`);
      if (rows) await count(page, rows);
      assert.equal(await page.locator('#rows .msg[data-id^=local]').count(), 0);
    }
    const top = () => page.evaluate(() => { document.querySelector('#scroll').scrollTop = 0; });
    await top();
    await page.locator('#rows .msg[data-id=u0]').waitFor();
    await shot('E1 图片消息只有一份');
    // 正式记录后来又更新一次、断线重读，缩略图都还在。
    await land(page, 'u0', 2, '两张图比一下', { point: 'x' });
    await page.evaluate(() => { seq += 5; push({}); });
    await page.waitForTimeout(150);
    await top();
    await page.locator('#rows .msg[data-id=u0]').waitFor();
    assert.equal(await page.locator('#rows .msg[data-id^=local]').count(), 0);
    assert.equal(await page.locator('#rows .msg[data-id=u0] .shot :is(img, canvas)').count(), 2);
    assert.equal(await page.locator('#rows .msg .fname').count(), 0);
  }, options);

  test('图片 2：同样的话按先后一一对应，图片数不同就不是同一条', async ({ page }) => {
    await count(page, 1);
    await noTurn(page);
    await send(page, 1, '看图'); await send(page, 2, '看图'); await send(page, 1, '看图');
    await count(page, 4);
    const locals = () => page.evaluate(() => document.querySelectorAll('#rows .msg[data-id^=local]').length);
    await land(page, 'a', 1, '看图'); assert.equal(await locals(), 2, '一条正式记录只认一条');
    // 断线重读：已经认过的不再认第二次。
    await page.evaluate(() => { seq += 5; push({}); });
    await page.waitForTimeout(150);
    assert.equal(await locals(), 2);
    // 终端里插进来的一条不算，后面的照样对得上。
    await land(page, 't', 0, '看图'); assert.equal(await locals(), 2);
    await land(page, 'b', 2, '看图'); assert.equal(await locals(), 1);
    await land(page, 'c', 1, '看图'); assert.equal(await locals(), 0);
    await count(page, 5);
    // 之后再来的同文消息是新的一条。
    await land(page, 'd', 1, '看图'); await count(page, 6);
    assert.equal(await page.locator('#rows .msg[data-id=d] .fname').innerText(), '图片');
    // 原文差一个字也不合并。
    await send(page, 1, '再看'); await land(page, 'e', 1, '再看看');
    assert.equal(await locals(), 1);
  }, options);

  test('图片 3：运行中带图的不能排队，内容都留着，空闲后照常发', async ({ page, shot }) => {
    await count(page, 1);
    const turn = (state) => page.evaluate((v) => { const row = { id: 'one', title: '测试', source: 'pi', projectId: 'p', live: true, state: v, updatedAt: 2 }; push({ session: row }); hostReceive([{ event: 'agents.changed', data: { agents: [row] } }]); }, state);
    await turn('running');
    await page.waitForFunction(() => document.querySelector('#send').getAttribute('aria-label') === '排队');
    await paste(page, [['图1.png'], ['图2.png']]);
    await page.waitForFunction(() => document.querySelectorAll('.thumb').length === 2 && !document.querySelector('.thumb.loading'));
    await page.fill('#input', '排队看图');
    await page.press('#input', 'Enter');
    await page.getByText('带附件的消息不能排队或插话').waitFor();
    await shot('I5 带附件不能排队');
    assert.equal(await page.evaluate(() => sent.length), 0);
    assert.equal(await page.inputValue('#input'), '排队看图');
    assert.equal(await page.locator('.thumb').count(), 2);
    await turn('idle');
    await page.waitForFunction(() => document.querySelector('#send').getAttribute('aria-label') === '发送');
    await page.press('#input', 'Enter');
    await page.waitForFunction(() => sent.length === 1);
    assert.equal(await page.evaluate(() => sent[0].attachments.length), 2);
  }, options);

  test('图片 4：路径和固定说明不显示，用户自己写的路径照样显示', async ({ page, shot }) => {
    await count(page, 1);
    const pi = '/Users/demo/Library/Caches/local.muyun.desktop/attachments/draft-Ab12Cd/file-Ef34Gh.png';
    const bridge = `/ccbt/clipboard/muyun-${'a'.repeat(32)}.webp`;
    const note = '请先用 read 工具看这些图片。';
    await send(page, 2, '哪张更清楚？');
    await land(page, 'p1', 0, `${note}\n${pi}\n${pi.replace('Ef34Gh', 'Zz99Zz')}\n哪张更清楚？`);
    assert.equal(await page.locator('#rows .msg[data-id^=local]').count(), 0);
    assert.equal(await page.locator('#rows .msg[data-id=p1] .shot :is(img, canvas)').count(), 2);
    await land(page, 'p2', 0, `第一行\n\n第二行\n@${bridge}`);
    await land(page, 'p3', 0, `${pi}`);
    const said = (id) => page.evaluate((k) => document.querySelector(`#rows .msg[data-id=${k}]`).innerText.trim(), id);
    assert.match(await said('p1'), /^哪张更清楚？$/);
    assert.match(await said('p2'), /^图片\s+第一行\n\n第二行$/);
    assert.equal(await said('p3'), '图片');
    // 块里带了路径或随机名，也只写“图片”。
    await land(page, 'p4', 0, '', { blocks: [{ id: 'i', type: 'image', name: pi }, { id: 'j', type: 'image', name: bridge.split('/').pop() }, { id: 'k', type: 'image', name: '座位图.png' }] });
    assert.deepEqual(await page.locator('#rows .msg[data-id=p4] .fname').allInnerTexts(), ['图片', '图片', '座位图.png']);
    const own = `看 /Users/demo/a.png\n/Users/demo/b.png\n${note}`;
    await land(page, 'p5', 0, own);
    assert.equal(await said('p5'), own);
    assert.ok(!(await page.innerText('#rows')).includes('muyun'));
    await page.locator('#rows .msg[data-id=p4]').scrollIntoViewIfNeeded();
    await shot('E2 没有缩略图时的占位');
  }, options);

  test('图片 5：上限按宿主公布的来，说清哪一个、为什么', async ({ page, shot }) => {
    const said = (text) => page.locator('#dockNote', { hasText: text }).waitFor();
    const thumbs = () => page.locator('.thumb').count();
    await paste(page, [['动图.gif', 'image/gif'], ['大图.png', 'image/png', 3000], ['好图.png']]);
    await said('“动图.gif”没有添加：只能发 PNG、JPEG 和 WebP 图片。“大图.png”（3 KB）没有添加：单个最多 2 KB。');
    assert.equal(await thumbs(), 1);
    await shot('E3 上限说明');
    await paste(page, [['二.png', 'image/png', 1900], ['三.png', 'image/png', 1900], ['四.png', 'image/png', 1900]]);
    await said('“四.png”没有添加：加上以后，一条消息的附件会超过 5 KB。');
    assert.equal(await thumbs(), 3);
    // 从选择框一次选多了：多出来的说明并清掉暂存。
    await page.waitForFunction(() => !document.querySelector('.thumb.loading'));
    await page.evaluate(() => { picked = [{ id: 'k1', name: '五.png', size: 10 }, { id: 'k2', name: '六.png', size: 10 }]; });
    await page.click('#plus'); await page.click('#pop [data-do=attach]');
    await said('“六.png”没有添加：一条消息最多 4 个附件。');
    assert.equal(await thumbs(), 4);
    assert.deepEqual(await page.evaluate(() => discarded), ['k2']);
    // 宿主自己拦下的也写明是哪一个。
    await page.click('.thumb button >> nth=0');
    await page.evaluate(() => { refuse = 'unsupported_type'; });
    await paste(page, [['假的.png']]);
    await said('“假的.png”：不能接收这种文件，没有添加。');
    assert.equal(await thumbs(), 3);
  }, options);

}
