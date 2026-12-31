// 演示用的模型、模式、命令和确认框。都是假的，只为了把界面走一遍。
const EFFORTS = [['low', '低'], ['medium', '中'], ['high', '高'], ['max', '最高']].map(([id, label]) => ({ id, label }));
const picker = (options, current, settable = true) => ({ current, settable, options });
const can = (extra) => ({ stop: true, queue: true, steer: true, answer: true, attach: true, slash: true, compact: true, rename: true, edit: true, regenerate: true, fork: true, tasks: true, ...extra });

const MAKE = {
  codex: () => ({
    model: picker([{ id: 'main', label: '通用模型 6.3', note: '日常使用', defaultEffort: 'medium' }, { id: 'large', label: '大模型 6.3', note: '更仔细，慢一些', defaultEffort: 'high' }, { id: 'small', label: '小模型 6.1', note: '快，适合小改动', efforts: ['low', 'medium'], defaultEffort: 'low' }], 'main'),
    effort: picker(EFFORTS, 'medium'),
    mode: picker([{ id: 'ask', label: '每次询问' }, { id: 'edit', label: '可改项目文件', note: '在项目外操作时询问' }, { id: 'all', label: '完全访问', note: '不再询问', risky: true }], 'edit'),
    usage: { used: 38400, total: 272000 }, can: can(),
  }),
  pi: () => ({
    model: picker([
      ...['Sonnet 5.6', 'Opus 5.6', 'Haiku 5.5'].map((n) => ({ id: `a/${n}`, label: n, group: '供应商甲' })),
      ...['通用大', '通用中', '通用小', '代码专用', '长文专用', '看图专用', '实验版'].map((n) => ({ id: `b/${n}`, label: n, group: '供应商乙' })),
    ], 'a/Sonnet 5.6'),
    effort: picker([{ id: 'off', label: '关闭' }, ...EFFORTS], 'medium'),
    usage: { used: 171000, total: 200000 }, can: can(),
  }),
  cc101: () => ({
    model: picker([{ id: 'opus', label: 'Opus 5.6', note: '适合复杂任务' }, { id: 'sonnet', label: 'Sonnet 5.6', note: '日常使用' }, { id: 'haiku', label: 'Haiku 5.5', note: '最快', efforts: [] }], 'opus'),
    effort: picker(EFFORTS, 'high'),
    mode: picker([{ id: 'ask', label: '每次询问' }, { id: 'edit', label: '自动接受改动' }, { id: 'plan', label: '计划模式', note: '只出方案，不动文件' }, { id: 'all', label: '跳过所有确认', note: '不再询问', risky: true }], 'ask'),
    usage: { used: 96300, total: 200000 }, can: can({ steer: false, edit: false, regenerate: false }),
  }),
};

export function controlsOf(source, live = true) {
  const c = MAKE[source]();
  if (!live) {
    for (const k of ['model', 'effort', 'mode']) if (c[k]) c[k].settable = false;
    delete c.usage;
    c.can = { attach: true, slash: true, rename: true, edit: c.can.edit, regenerate: c.can.regenerate, fork: true };
  }
  return c;
}

/** 新会话页用的：标出不选时会用哪一项。 */
export function newControlsOf(source) {
  const c = controlsOf(source);
  for (const k of ['model', 'effort', 'mode']) if (c[k]) c[k].default = c[k].current;
  return c;
}

export const COMMANDS = [
  { id: 'c1', name: '/compact', insert: '/compact', args: '[说明]', note: '压缩上下文', kind: 'command', confirm: '前面的对话会换成一份摘要，之后它只记得摘要里的内容。' },
  { id: 'c2', name: '/clear', insert: '/clear', note: '清空上下文，重新开始', kind: 'command', opens: 'new' },
  { id: 'c3', name: '/review', insert: '/review', note: '检查还没提交的改动', kind: 'command' },
  { id: 'c4', name: '/model', insert: '/model', note: '选择模型', kind: 'command', terminal: true, opens: 'model' },
  { id: 'c5', name: '/init', insert: '/init', note: '给项目写一份说明', kind: 'command' },
  { id: 'c6', name: '/login', insert: '/login', note: '换登录的账号，会影响所有会话', kind: 'command', terminal: true },
  { id: 's1', name: '/release-notes', insert: '/release-notes', note: '按提交记录写更新说明', kind: 'skill' },
  { id: 's3', name: '/skill:tidy', insert: '$tidy', note: '整理目录里的文件名', kind: 'skill' },
  { id: 's2', name: '/make-chart', insert: '/make-chart', args: '<文件>', note: '用表格数据画图', kind: 'skill' },
];

export const PROMPTS = {
  run: {
    id: 'p-run', kind: 'approve', title: '想运行一条命令', why: '会修改本地数据库的表结构，然后运行测试。', cwd: '/Users/demo/work/seat-booking',
    body: { type: 'command', text: 'python manage.py migrate booking && python manage.py test booking' },
    options: [{ id: 'y', label: '允许', role: 'allow' }, { id: 'a', label: '这类都允许', role: 'allow', risky: true }, { id: 'n', label: '拒绝', role: 'deny' }],
  },
  edit: {
    id: 'p-edit', kind: 'approve', title: '想修改 booking/services.py', cwd: '/Users/demo/work/seat-booking',
    body: { type: 'diff', text: '@@ def create_booking(user, seat, slot_start)\n-    taken = Booking.objects.filter(\n-        seat=seat, slot_start=slot_start, status="active"\n-    ).exists()\n-    if taken:\n-        raise SeatTaken(seat)\n-    return Booking.objects.create(...)\n+    try:\n+        with transaction.atomic():\n+            return Booking.objects.create(...)\n+    except IntegrityError as err:\n+        raise SeatTaken(seat) from err' },
    options: [{ id: 'y', label: '允许这次修改', role: 'allow' }, { id: 'a', label: '允许，这个会话里不再询问 booking 文件夹的修改', role: 'allow', risky: true }, { id: 'n', label: '不允许', note: '可以在下面写清楚要怎么改', role: 'deny' }],
    input: { optionId: 'n', label: '告诉它换个做法', placeholder: '例如：先别动 services.py' },
  },
  plan: {
    id: 'p-plan', kind: 'approve', title: '写好了计划，要开始吗？', cancellable: true,
    body: { type: 'markdown', text: '## 改预约冲突\n\n1. 给 `Booking` 加唯一约束\n2. 把检查和写入放进**同一个事务**\n3. 补两个并发测试\n\n| 文件 | 改动 |\n|---|---|\n| `models.py` | 加约束 |\n| `services.py` | 改写入 |\n\n<img src=x onerror="window.hacked=1">\n\n先不动前端。' },
    options: [{ id: 'auto', label: '开始，改文件时不再逐个问', role: 'allow', risky: true }, { id: 'y', label: '开始，每次改文件都问我', role: 'allow' }, { id: 'n', label: '先不开始，继续改计划', role: 'deny' }],
    input: { optionId: 'n', placeholder: '例如：先补测试' },
  },
  choice: [
    { id: 'p-q1', kind: 'choice', title: '缺测的时段怎么补？', step: { index: 1, total: 2 }, options: [{ id: '1', label: '线性插值', note: '1 小时以内够用' }, { id: '2', label: '用邻站数据估算', note: '更准，要多花几分钟' }, { id: '3', label: '留空并标记' }], input: { placeholder: '也可以直接写你的要求' } },
    { id: 'p-q2', kind: 'choice', title: '导出哪些格式？', step: { index: 2, total: 2 }, multi: true, options: [{ id: '1', label: 'CSV' }, { id: '2', label: 'Excel' }, { id: '3', label: 'PDF 图表' }] },
  ],
};
