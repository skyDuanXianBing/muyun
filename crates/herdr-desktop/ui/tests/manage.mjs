// 左栏里分组、项目、会话的增删改查。由 run.mjs 载入。
import assert from 'node:assert/strict';

export function manageCases(test) {
  const log = (page, kind) => page.evaluate((k) => demo.log.filter(([n]) => n === k).map((x) => x[1]), kind);
  const right = (page, selector) => page.click(selector, { button: 'right' });
  const pick = (page, text) => page.locator('#pop .row, #sub .row', { hasText: text }).first().click();
  const add = async (page, text) => { await page.click('#addBtn'); await pick(page, text); };
  const focused = (page) => page.evaluate(() => document.activeElement.dataset.key || document.activeElement.id);
  const proj = (name) => `#tree .proj:has-text("${name}")`;
  const groups = (page) => page.evaluate(() => [...document.querySelectorAll('#tree .tag-row')].map((n) => n.dataset.tag));
  const note = (page, text) => page.locator('.side-note', { hasText: text });

  test('添加文件夹：＋、空白处右键、⌘O 都能加，加完直接到新会话', async ({ page, shot }) => {
    await page.click('#addBtn');
    const menu = await page.innerText('#pop');
    assert.match(menu, /添加文件夹\s*⌘O[\s\S]*新建项目[\s\S]*从 Git 克隆[\s\S]*新建分组[\s\S]*最近移走的/);
    await shot('01 添加菜单');
    await page.keyboard.press('Escape');
    assert.equal(await focused(page), 'add');
    const box = await page.locator('#tree').boundingBox();
    const end = await page.locator('#tree > :last-child').boundingBox();
    if (end.y + end.height < box.y + box.height - 6) { await page.mouse.click(box.x + 120, box.y + box.height - 3, { button: 'right' }); assert.equal(await page.innerText('#pop'), menu, '空白处是同一份菜单'); await page.keyboard.press('Escape'); }
    await right(page, '#sideHead');
    assert.equal(await page.innerText('#pop'), menu);
    await pick(page, '添加文件夹');
    await page.locator(proj('reading-list')).waitFor();
    await page.locator('.start').waitFor();
    await page.waitForFunction(() => document.activeElement.id === 'input');
    await shot('02 添加后直接到新会话');
    await page.keyboard.press('Meta+o');
    await page.getByText('它已经在左栏里了').waitFor();
    assert.equal(await page.locator(proj('reading-list')).count(), 1, '同一个文件夹不重复加');
    // 一次选几个，有加不上的要说明。
    await page.evaluate(() => { demo.flags.pick = ['/Users/demo/a-one', '/Users/demo/locked', '/Volumes/disk/x']; });
    await right(page, '[data-key=t-lab]'); await pick(page, '添加文件夹');
    await page.locator('#ask', { hasText: '有 2 个文件夹没有加上' }).waitFor();
    assert.match(await page.innerText('#ask'), /locked[\s\S]*x：.*磁盘没有挂上/);
    await shot('03 有加不上的');
    await page.keyboard.press('Escape');
    assert.equal(await page.getAttribute(proj('a-one'), 'data-tag'), 'lab');
  });

  test('父文件夹：先加它本身，再给分别添加；扫描可以停', async ({ page, shot }) => {
    await page.evaluate(() => { demo.flags.pick = ['/Users/demo/code']; demo.flags.slowScan = 20000; });
    await add(page, '添加文件夹');
    await page.locator(proj('code')).waitFor();
    await note(page, '正在看“code”').locator('.link').click();
    await page.waitForFunction(() => demo.log.some(([k]) => k === 'scan-stop'));
    await page.locator('.side-note').waitFor({ state: 'detached' });
    await right(page, proj('code')); await pick(page, '从左栏移走');
    await page.locator(proj('code')).waitFor({ state: 'detached' });
    await page.evaluate(() => { demo.flags.pick = ['/Users/demo/code']; demo.flags.slowScan = 60; });
    await add(page, '添加文件夹');
    await note(page, '里有 3 个项目').waitFor();
    await shot('04 父文件夹提示');
    await note(page, '里有 3 个项目').locator('.link').click();
    await page.locator('.checks .check').nth(1).click();
    assert.equal(await page.evaluate(() => document.querySelector('.all input').indeterminate), true);
    await shot('05 分别添加');
    await page.click('#ask [value=yes]');
    await page.locator('#ask').waitFor({ state: 'detached' });
    await page.locator(proj('blog')).waitFor();
    assert.deepEqual((await log(page, 'add')).at(-1).paths, ['/Users/demo/code/blog', '/Users/demo/code/tools/notes']);
    await page.waitForFunction(() => ![...document.querySelectorAll('#tree .proj .cut')].some((n) => n.textContent === 'code'));
  });

  test('从访达拖进来：落在哪个分组就加到哪个分组', async ({ page }) => {
    await page.evaluate(() => {
      demo.drag(['/Users/demo/dragged']);
      const data = new DataTransfer();
      data.items.add(new File([], 'dragged'));
      const row = document.querySelector('[data-key=p-tide]');
      const fire = (type) => row.dispatchEvent(new DragEvent(type, { bubbles: true, cancelable: true, dataTransfer: data }));
      window.took = !fire('dragover');
      window.marked = document.querySelector('.tag-row.drop')?.dataset.tag;
      fire('drop');
    });
    assert.deepEqual(await page.evaluate(() => [window.took, window.marked]), [true, 'lab']);
    await page.locator(proj('dragged')).waitFor();
    assert.equal(await page.getAttribute(proj('dragged'), 'data-tag'), 'lab');
    assert.equal(await page.locator('.drop-in, .tag-row.drop').count(), 0);
  });

  test('新建项目：记住位置，重名不覆盖，组字回车不提交', async ({ page, shot }) => {
    await add(page, '新建项目');
    await page.waitForFunction(() => document.querySelector('[name=parent]').value === '/Users/demo/work');
    assert.equal(await page.evaluate(() => document.activeElement.name), 'name');
    await page.click('#ask [value=yes]');
    await page.locator('.form-err', { hasText: '先起个名字' }).waitFor();
    await page.fill('[name=name]', 'old-site');
    await shot('06 新建项目');
    await page.evaluate(() => document.querySelector('[name=name]').dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', isComposing: true, bubbles: true, cancelable: true })));
    assert.equal((await log(page, 'create-project')).length, 0);
    await page.keyboard.press('Enter');
    await page.locator('.form-err', { hasText: '已经有同名的文件夹' }).waitFor();
    await shot('07 位置被占');
    await page.click('#placePick');
    await page.waitForFunction(() => document.querySelector('[name=parent]').value === '/Users/demo/code');
    await page.selectOption('[name=tagId]', 'home');
    await page.click('#ask [value=yes]');
    await page.locator(proj('old-site')).waitFor();
    assert.deepEqual((await log(page, 'create-project')).at(-1), { name: 'old-site', parent: '/Users/demo/code', git: true, tagId: 'home' });
    await page.waitForFunction(() => document.activeElement.id === 'input');
    await add(page, '新建项目');
    assert.equal(await page.inputValue('[name=parent]'), '/Users/demo/code', '记住上次的位置');
  });

  test('克隆：猜文件夹名、拒绝带密码、进度、取消、失败重试', async ({ page, shot }) => {
    await page.evaluate(() => { demo.flags.slowClone = 60; });
    await add(page, '从 Git 克隆');
    await page.fill('[name=url]', 'https://me:secret@example.com/a/clock.git');
    assert.equal(await page.inputValue('#ask [name=name]'), 'clock');
    await page.click('#ask [value=yes]');
    await page.locator('.form-err', { hasText: '密码或令牌' }).waitFor();
    assert.equal((await log(page, 'clone')).length, 0, '带密码的地址不发给宿主');
    await page.fill('[name=url]', 'git@example.com:a/clock.git');
    assert.equal(await page.inputValue('#ask [name=name]'), 'clock');
    await shot('08 克隆');
    await page.click('#ask [value=yes]');
    await note(page, '正在克隆 clock').locator('[role=progressbar]').waitFor();
    await shot('09 克隆进度');
    await page.locator(proj('clock')).waitFor();
    await page.locator('.side-note').waitFor({ state: 'detached' });
    await page.waitForFunction(() => document.activeElement.id === 'input');
    const start = async (name) => { await add(page, '从 Git 克隆'); await page.fill('[name=url]', `https://example.com/a/${name}`); await page.click('#ask [value=yes]'); };
    await page.evaluate(() => { demo.flags.slowClone = 400; });
    await start('one');
    await note(page, '正在克隆 one').locator('.link', { hasText: '取消' }).click();
    await page.getByText('已取消克隆').waitFor();
    assert.equal(await page.locator(proj('one')).count(), 0);
    await page.evaluate(() => { demo.flags.slowClone = 30; demo.flags.failClone = 'auth_required'; });
    await start('two');
    await note(page, '远程要求登录').waitFor();
    await shot('10 克隆失败');
    await note(page, '远程要求登录').locator('.link').click();
    assert.equal(await page.inputValue('[name=url]'), 'https://example.com/a/two');
    // 克隆时去看别的会话，完成后不抢走画面。
    await page.evaluate(() => { demo.flags.slowClone = 150; });
    await page.click('#ask [value=yes]');
    await note(page, '正在克隆 two').waitFor();
    await page.click('.agent[data-id=t1]');
    await note(page, 'two 已经克隆好').waitFor();
    assert.equal(await page.getAttribute('.agent[aria-current]', 'data-id'), 't1');
  });

  test('分组：新建、空分组、改名、换颜色、上下移、删除', async ({ page, shot }) => {
    await add(page, '新建分组');
    await page.fill('[name=name]', '课程资料');
    await shot('11 新建分组');
    await page.click('#ask [value=yes]');
    await page.locator('[data-key=t-green]', { hasText: '课程资料' }).waitFor();
    assert.deepEqual(await groups(page), ['work', 'lab', 'home', 'green', 'none']);
    await page.locator('#tree .hint-row', { hasText: '还没有项目' }).waitFor();
    assert.equal(await focused(page), 't-green');
    await shot('12 空分组');
    await right(page, '[data-key=t-green]'); await page.click('#pop [data-sub=recolor]');
    await page.locator('#sub .row', { hasText: '紫色' }).click();
    await page.locator('[data-key=t-purple]', { hasText: '课程资料' }).waitFor();
    assert.equal(await page.getAttribute('[data-key=t-purple]', 'aria-expanded'), 'true');
    await right(page, '[data-key=t-purple]'); await pick(page, '上移');
    await page.waitForFunction(() => document.querySelectorAll('.tag-row')[2].dataset.tag === 'purple');
    // 没有项目的分组直接删，有项目的要确认。
    await right(page, '[data-key=t-purple]'); await pick(page, '删除分组');
    await page.locator('[data-key=t-purple]').waitFor({ state: 'detached' });
    await right(page, '[data-key=t-work]'); await pick(page, '删除分组');
    assert.match(await page.innerText('#ask'), /2 个项目会移到“未分组”，不会关闭/);
    await page.click('#ask [value=no]');
    assert.equal((await log(page, 'tag-delete')).length, 1);
    await right(page, '[data-key=t-work]'); await pick(page, '删除分组');
    await page.click('#ask [value=yes]');
    await page.waitForFunction(() => document.querySelector('[data-key=t-none] .n').textContent === '3');
    // 用完 13 种颜色后说明原因。
    await page.evaluate(async () => { for (const c of ['work', 'green', 'purple', 'red', 'yellow', 'teal', 'cyan', 'indigo', 'lime', 'brown', 'rose']) await demo.call('tag.create', { tagId: c, name: c }); });
    await add(page, '新建分组');
    await page.locator('#ask', { hasText: '最多 13 个' }).waitFor();
  });

  test('分组拖动换先后，未分组始终在最后', async ({ page, shot }) => {
    await page.evaluate(() => document.querySelectorAll('#tree .tag[aria-expanded=true]').forEach((n) => n.click()));
    const drag = async (from, to, part) => {
      const a = await page.locator(from).boundingBox(), b = await page.locator(to).boundingBox();
      await page.mouse.move(a.x + 60, a.y + 10);
      await page.mouse.down();
      await page.mouse.move(a.x + 66, a.y + 20, { steps: 3 });
      await page.mouse.move(b.x + 80, b.y + b.height * part, { steps: 5 });
    };
    await drag('[data-key=t-home]', '[data-key=t-work]', 0.2);
    await page.locator('.drag-line:visible').waitFor();
    await shot('13 拖动分组');
    await page.mouse.up();
    await page.waitForFunction(() => document.querySelector('.tag-row').dataset.tag === 'home');
    await drag('[data-key=t-home]', '[data-key=t-none]', 0.9);
    await page.mouse.up();
    await page.waitForFunction(() => document.querySelector('.tag-row').dataset.tag === 'work');
    assert.deepEqual(await groups(page), ['work', 'lab', 'home', 'none']);
    assert.deepEqual((await log(page, 'tag-move')).at(-1), { tagId: 'home', before: null });
  });

  test('移走：不删文件，运行中先列出，撤销后位置和分组都回来', async ({ page, shot }) => {
    const order = () => page.evaluate(() => [...document.querySelectorAll('#tree .proj')].map((n) => `${n.dataset.tag}/${n.dataset.id}`));
    const before = await order();
    await right(page, '[data-key=p-photo]'); await pick(page, '从左栏移走');
    await page.locator('[data-key=p-photo]').waitFor({ state: 'detached' });
    assert.equal(await page.locator('#ask').count(), 0, '没有会话在跑就不打断');
    await note(page, '已移走“photo-sorter”').locator('.link').click();
    await page.locator('[data-key=p-photo]').waitFor();
    assert.deepEqual(await order(), before);
    await right(page, '[data-key=p-seat]'); await pick(page, '从左栏移走');
    assert.match(await page.innerText('#ask'), /文件和会话记录都不会删除[\s\S]*个会话正在运行/);
    await shot('14 移走运行中的项目');
    await page.click('#ask [value=yes]');
    await page.locator('[data-key=p-seat]').waitFor({ state: 'detached' });
    assert.equal((await log(page, 'remove')).at(-1).confirm, true);
    await shot('15 移走后可撤销');
    await note(page, '已移走').locator('.say .icon-btn').click();
    await page.click('#addBtn');
    await page.click('#pop [data-sub=removed]');
    await page.locator('#sub .row', { hasText: '图书馆预约' }).waitFor();
    await shot('16 最近移走的');
    await page.locator('#sub .row', { hasText: '图书馆预约' }).click();
    await page.locator('[data-key=p-seat]').waitFor();
    assert.deepEqual(await order(), before);
  });

  test('多选项目：⌘ 点、⇧ 连选，批量移组、排先后、移走', async ({ page, shot }) => {
    await page.click('[data-key=p-seat]');
    await page.click('[data-key=p-shift]', { modifiers: ['Meta'] });
    await page.click('[data-key=p-survey]', { modifiers: ['Shift'] });
    await page.locator('#pickBar', { hasText: '已选 3 个' }).waitFor();
    assert.equal(await page.getAttribute('[data-key=p-shift]', 'aria-expanded'), 'false', '选的时候不展开');
    await shot('17 多选项目');
    await page.click('[data-key=pick-move]'); await pick(page, '个人');
    await page.waitForFunction(() => document.querySelectorAll('.proj[data-tag=home]').length === 5);
    const sent = (await log(page, 'move-many')).at(-1);
    assert.deepEqual(sent, { projectIds: ['shift', 'tide', 'survey'], tagId: 'home' }, '换分组时不带先后');
    assert.equal(await page.locator('#pickBar').isVisible(), false);
    // 同一分组里几个一起拖，只发先后。
    await page.click('[data-key=p-survey]', { modifiers: ['Meta'] });
    await page.click('[data-key=p-photo]', { modifiers: ['Meta'] });
    const a = await page.locator('[data-key=p-photo]').boundingBox();
    const first = await page.evaluate(() => document.querySelector('.proj[data-tag=home]').dataset.id);
    const top = () => page.locator(`[data-key=p-${first}]`).boundingBox();
    await page.mouse.move(a.x + 60, a.y + 10); await page.mouse.down(); await page.mouse.move(a.x + 66, a.y - 4, { steps: 3 });
    // 起点靠近列表底边，停得久会自动滚动，所以先离开底边，再按当时的位置放下。
    let b = await top(); await page.mouse.move(b.x + 80, b.y + 3, { steps: 6 });
    b = await top(); await page.mouse.move(b.x + 80, b.y + 3); await page.mouse.up();
    await page.waitForFunction((id) => demo.log.some(([k, v]) => k === 'move-many' && v.before === id && v.tagId === undefined), first);
    await page.locator('#pickBar').waitFor({ state: 'hidden' });
    await page.click('[data-key=p-photo]', { modifiers: ['Meta'] });
    await page.keyboard.press('Shift+ArrowDown');
    assert.match(await page.innerText('#pickBar'), /已选 2 个/);
    await page.click('[data-key=pick-remove]');
    assert.match(await page.innerText('#ask'), /移走 2 个项目？/);
    await page.keyboard.press('Escape');
    await page.focus('[data-key=p-photo]');
    await page.keyboard.press('Escape');
    assert.equal(await page.locator('#pickBar').isVisible(), false, 'Esc 取消选择');
  });

  test('会话：多选归档，从列表移除能撤销也能以后恢复', async ({ page, shot }) => {
    const ids = await page.evaluate(() => [...document.querySelectorAll('#tree .item-row[data-menu=sess]')].map((n) => n.dataset.id));
    const idle = await page.evaluate((list) => list.filter((id) => !demo.records.get(id).session.live), ids);
    assert.ok(idle.length >= 2);
    const at = (id) => `#tree [data-key=s-${id}]`;
    await right(page, at('s1'));
    assert.doesNotMatch(await page.innerText('#pop'), /从列表移除/, '正在运行的没有这一项');
    await page.keyboard.press('Escape');
    await right(page, at(idle[0])); await pick(page, '从列表移除');
    await page.locator(at(idle[0])).waitFor({ state: 'detached' });
    await note(page, '已从列表移除').locator('.link').click();
    await page.locator(at(idle[0])).waitFor();
    await page.click(at(idle[0]), { modifiers: ['Meta'] });
    await page.click(at(idle[1]), { modifiers: ['Meta'] });
    await shot('18 多选会话');
    await page.click('[data-key=pick-more]'); await pick(page, '从列表移除');
    await page.locator(at(idle[1])).waitFor({ state: 'detached' });
    await add(page, '从列表移除的会话');
    await page.locator('.set-list li').nth(1).waitFor();
    await shot('19 从列表移除的会话');
    await page.locator('.set-list .btn').first().click();
    await page.waitForFunction(() => document.querySelectorAll('.set-list li').length === 1);
    await page.locator('.set-list .btn').first().click();
    await page.locator('#setPage', { hasText: '没有从列表移除的会话' }).waitFor();
    await page.keyboard.press('Escape');
    for (const id of idle.slice(0, 2)) await page.locator(at(id)).waitFor();
    await page.click(at(idle[0]), { modifiers: ['Meta'] });
    await page.click(at(idle[1]), { modifiers: ['Meta'] });
    await page.click('[data-key=pick-archive]');
    await page.locator('[data-key=z-seat]', { hasText: '已归档（2）' }).waitFor();
  });

  test('排序、筛选、搜索：条件写在上面，能一次清掉', async ({ page, shot }) => {
    await page.click('#lookBtn'); await pick(page, '只看有会话在跑的');
    await page.locator('.look-row', { hasText: '有会话在跑的项目' }).waitFor();
    assert.equal(await page.locator('#pop').isVisible(), true, '接着改别的条件');
    assert.ok(await page.locator('#tree .proj').count() < 7);
    await pick(page, 'cc101');
    await page.locator('.look-row', { hasText: 'cc101' }).waitFor();
    await shot('20 排序和筛选');
    await page.keyboard.press('Escape');
    await page.waitForFunction(() => [...document.querySelectorAll('#tree .sess .src')].every((n) => n.textContent === 'cc101'));
    await page.click('.look-row .link');
    await page.waitForFunction(() => document.querySelectorAll('#tree .proj').length === 7);
    assert.equal(await page.locator('.look-row').count(), 0);
    await page.click('#lookBtn'); await pick(page, '最近使用'); await page.keyboard.press('Escape');
    const used = await page.evaluate(() => [...document.querySelectorAll('.proj[data-tag=home]')].map((n) => n.dataset.id));
    assert.deepEqual(used, await page.evaluate(() => ['recipe', 'photo'].sort((a, b) => { const t = (id) => Math.max(...[...demo.records.values()].filter((r) => r.session.projectId === id).map((r) => r.session.updatedAt)); return t(b) - t(a); })));
    await right(page, '[data-key=p-seat]');
    assert.doesNotMatch(await page.innerText('#pop'), /上移|下移/, '按最近使用排时不能手动排');
    await page.keyboard.press('Escape');
    await page.fill('#q', '研究');
    await page.waitForFunction(() => document.querySelectorAll('#tree .proj').length === 2 && document.querySelectorAll('.tag-row').length === 1);
    await page.fill('#q', 'tide-gauge');
    await page.waitForFunction(() => document.querySelector('#tree .proj')?.dataset.id === 'tide');
  });

  test('文件夹打不开：标明原因，可从新位置添加，旧的留着由用户移走', async ({ page, shot }) => {
    await page.evaluate(() => { demo.lose('recipe', 'offline'); demo.lose('photo', 'gone'); });
    const row = page.locator('#tree .lost', { hasText: '磁盘没有挂上' });
    await row.waitFor();
    await shot('21 磁盘没挂上');
    const click = (from, text) => from.locator('.link', { hasText: text }).click();
    // 演示宿主读走预设以后才算选完，下一次的预设不会盖掉这一次的。
    const pick = async (from, paths) => { await page.evaluate((x) => { demo.flags.pick = x; }, paths); await click(from, '从新位置添加'); await page.waitForFunction(() => demo.flags.pick === null); };
    // 取消选择、选了几个、选的地方加不上，都什么也不改。
    await pick(row, []);
    await pick(row, ['/Users/demo/a', '/Users/demo/b']);
    await page.getByText('请只选一个文件夹').waitFor();
    assert.equal((await log(page, 'add')).length, 0);
    await pick(row, ['/Users/demo/locked']);
    await page.getByText('系统不允许这个操作').waitFor();
    assert.equal(await row.locator('.link', { hasText: '从新位置添加' }).count(), 1);
    // 改过的名字和分组带过去。
    await pick(row, ['/Users/demo/new/recipe-notes']);
    await row.locator('.link', { hasText: '移走旧的' }).waitFor();
    assert.deepEqual((await log(page, 'add')).at(-1), { paths: ['/Users/demo/new/recipe-notes'], tagId: 'home' });
    assert.equal((await log(page, 'rename')).at(-1).name, '食谱笔记');
    assert.equal(await page.locator('#tree .proj[data-tag=home]:has-text("食谱笔记")').count(), 2, '旧的还在');
    assert.equal((await log(page, 'remove')).length, 0);
    await shot('24 从新位置添加以后');
    await click(row, '移走旧的');
    if (await page.locator('#ask').count()) await page.click('#ask [value=yes]');
    await page.locator('[data-key=p-recipe]').waitFor({ state: 'detached' });
    // 没改过名的不去改名。
    await pick(page.locator('#tree .lost', { hasText: '文件夹不在了' }), ['/Users/demo/new/photos']);
    await page.locator(proj('photos')).waitFor();
    assert.equal((await log(page, 'rename')).length, 1);
  });

  test('一个项目都没有：左栏和正文都有大按钮', async ({ page, shot }) => {
    await page.evaluate(() => demo.call('project.remove', { projectIds: ['seat', 'shift', 'tide', 'survey', 'recipe', 'photo', 'sand'], confirm: true }));
    await page.locator('.tree-empty .btn').first().waitFor();
    await page.keyboard.press('Meta+n');
    await shot('22 还没有项目');
    await page.click('.tree-empty [data-do=add-folder]');
    await page.locator(proj('reading-list')).waitFor();
    assert.equal(await page.locator('.tree-empty').count(), 0);
  });

  test('项目在仓库的子目录里：文件面板先看所选文件夹，最多往上到仓库根', async ({ page, shot }) => {
    await page.evaluate(() => { document.querySelector('[data-key=p-survey]').scrollIntoView(); });
    await right(page, '[data-key=p-survey]'); await pick(page, '打开文件夹');
    const rows = () => page.evaluate(() => [...document.querySelectorAll('#panel .d-row')].map((n) => n.textContent.trim()));
    await page.locator('#panel .d-row', { hasText: 'README.md' }).waitFor();
    assert.deepEqual(await rows(), ['上一级：survey-clean', 'README.md']);
    await page.click('#panel .d-up');
    await page.locator('#panel .d-row[data-do=d-dir]').waitFor();
    await page.waitForFunction(() => document.querySelectorAll('#panel .d-row').length === 3);
    assert.deepEqual(await rows(), ['回到项目文件夹：scripts', 'scripts', 'README.md'], '到仓库根为止，原来那层还展开着');
    await shot('23 往上看到仓库根');
    await page.evaluate(() => { const b = document.querySelector('#panel .d-up'); b.dataset.path = '/Users/demo'; b.click(); });
    assert.equal((await rows())[0], '回到项目文件夹：scripts', '不能越过仓库根');
    await page.evaluate(() => { document.querySelector('#panel .d-up').dataset.path = '/Users/demo/lab/survey-clean/scripts'; });
    await page.click('#panel .d-up');
    await page.waitForFunction(() => document.querySelectorAll('#panel .d-row').length === 2);
    // 列目录和搜索都带上项目，宿主按它的范围拦，不借用别的项目。
    await page.fill('#panel .d-find input', 'README');
    await page.locator('#panel .d-row mark').first().waitFor();
    for (const kind of ['files.list', 'files.search']) { const asked = await log(page, kind); assert.ok(asked.length && asked.every((x) => x.projectId === 'survey'), kind); }
    const ask = (method, params) => page.evaluate(async ([m, p]) => { const { call } = await import('app/js/bridge/index.js'); return call(m, p).then(() => 'ok', (e) => e.code); }, [method, params]);
    const tide = '/Users/demo/lab/tide-gauge';
    for (const [method, more] of [['files.list', {}], ['files.search', { query: 'a', limit: 5 }]]) {
      assert.equal(await ask(method, { path: tide, projectId: 'survey', ...more }), 'denied', '别的项目的文件夹');
      assert.equal(await ask(method, { path: tide, ...more }), 'ok', '旧页面不带项目');
      assert.equal(await ask(method, { path: '/Users/demo', ...more }), 'denied', '不在任何项目里');
    }
    // 同一个文件夹先被别的项目的链接打开过（会被拦），再从自己的项目打开，不沿用那边的编号。
    await page.evaluate(() => { const b = document.querySelector('#panel .d-row[data-do=file]'); Object.assign(b.dataset, { kind: 'dir', path: '/Users/demo/lab/tide-gauge' }); b.click(); });
    const shown = page.locator('#panel .p-page:not([hidden])');
    await shown.locator('.d-msg', { hasText: '重试' }).waitFor();
    await right(page, '[data-key=p-tide]'); await pick(page, '打开文件夹');
    await shown.locator('.d-row').first().waitFor();
    // 普通项目没有这一行。
    await right(page, '[data-key=p-seat]'); await pick(page, '打开文件夹');
    await page.locator('#panel .p-page:not([hidden]) .d-row', { hasText: 'manage.py' }).waitFor();
    assert.equal(await page.locator('#panel .p-page:not([hidden]) .d-up').count(), 0);
  });

  test('会话原来的文件夹不在了：说清原因，文字留着', async ({ page }) => {
    await page.fill('#input', '接着做');
    await page.evaluate(() => { demo.allow(); demo.flags.refuse = { code: 'original_folder_missing' }; });
    await page.click('.agent[data-id=t1]');
    await page.locator('#input:enabled').waitFor();
    await page.fill('#input', '接着做');
    await page.keyboard.press('Enter');
    await page.locator('#dockNote', { hasText: '原来的文件夹不在了' }).waitFor();
    assert.equal(await page.inputValue('#input'), '接着做');
  });

  const ALL = 'tagManage,projectAdd,folderDrop,folderScan,projectCreate,projectClone,projectRemove,projectBatch,sessionHide,sessionBatch,historyFilter';
  test('能力都关掉：入口全部收起，原来的功能照旧', async ({ page }) => {
    assert.equal(await page.locator('#addBtn').isVisible(), false);
    await right(page, '#sideHead');
    assert.equal(await page.locator('#pop').isVisible(), false);
    await page.click('[data-key=p-shift]', { modifiers: ['Meta'] });
    assert.equal(await page.locator('#pickBar').isVisible(), false);
    await right(page, '[data-key=t-work]');
    assert.doesNotMatch(await page.innerText('#pop'), /添加|新建|换颜色|删除/);
    await page.keyboard.press('Escape');
    await right(page, '[data-key=p-seat]');
    assert.match(await page.innerText('#pop'), /关闭项目/);
    await page.keyboard.press('Escape');
    await page.click('#lookBtn');
    assert.doesNotMatch(await page.innerText('#pop'), /会话来源/);
    await page.keyboard.press('Escape');
    await page.keyboard.press('Meta+Shift+p');
    assert.doesNotMatch(await page.innerText('#pop'), /添加文件夹|克隆|新建分组/);
    await page.keyboard.press('Escape');
    await page.evaluate(() => demo.lose('photo', 'gone'));
    await page.locator('.lost', { hasText: '文件夹不在了' }).waitFor();
    assert.equal(await page.locator('.lost .link').count(), 0);
  }, { without: ALL });

  for (const theme of ['light', 'dark']) test(`左栏管理的外观：${theme}`, async ({ page, shot }) => {
    await page.click('[data-key=p-seat]', { modifiers: ['Meta'] });
    await page.click('[data-key=p-shift]', { modifiers: ['Meta'] });
    await page.evaluate(() => { demo.lose('photo', 'denied'); demo.flags.slowClone = 3000; });
    await add(page, '从 Git 克隆');
    await page.fill('[name=url]', 'https://example.com/a/clock');
    await shot(`30 表单 ${theme}`);
    await page.click('#ask [value=yes]');
    await note(page, '正在克隆').waitFor();
    await shot(`31 左栏 ${theme}`);
    const wide = await page.evaluate(() => { const s = document.querySelector('#side'); return s.scrollWidth - s.clientWidth; });
    assert.ok(wide <= 0, `左栏横向溢出 ${wide}`);
    await add(page, '新建分组');
    await shot(`32 新建分组 ${theme}`);
  }, { theme });
}
