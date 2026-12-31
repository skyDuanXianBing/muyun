// 演示用的文件系统，全部在内存里。
import { EVIL, PROJECTS, SHOT } from './data.js';

const SEAT = PROJECTS[0].path;
const svgUrl = (svg) => `data:image/svg+xml;charset=utf-8,${encodeURIComponent(svg)}`;

const services = `"""座位预约的写入入口。所有改动都经过这里。"""
from datetime import timedelta

from django.conf import settings
from django.db import IntegrityError, transaction
from django.utils import timezone

from .models import Booking, Room, Seat


class SeatTaken(Exception):
    """座位已经被别人约走。"""

    def __init__(self, seat):
        super().__init__(f"座位 {seat.label} 已被预约")
        self.seat = seat


class RoomClosed(Exception):
    """阅览室当天不开放。"""


def ensure_open(room: Room, day) -> None:
    if room.holidays.filter(date=day).exists():
        raise RoomClosed(room.name)


def create_booking(user, seat: Seat, slot_start):
    ensure_open(seat.room, slot_start.date())
    try:
        with transaction.atomic():
            return Booking.objects.create(
                user=user, seat=seat, slot_start=slot_start, status="active"
            )
    except IntegrityError as err:
        raise SeatTaken(seat) from err


def cancel_booking(booking: Booking) -> None:
    booking.status = "cancelled"
    booking.save(update_fields=["status"])
` + Array.from({ length: 24 }, (_, i) => `

def report_slot_${i + 1}(room: Room, day):
    """第 ${i + 1} 个时段的入座情况。"""
    start = timezone.make_aware(day) + timedelta(hours=${8 + (i % 14)})
    taken = Booking.objects.filter(seat__room=room, slot_start=start, status="active")
    return {"start": start.isoformat(), "taken": taken.count(), "limit": settings.ROOM_LIMIT}
`).join('');

const flow = `# 预约流程

从选座到签到的完整过程。实现见 [services.py](../booking/services.py:31)，错误码见 [错误码对照](errors.md)。

## 一次预约

\`\`\`mermaid
sequenceDiagram
  participant 读者
  participant 服务
  participant 数据库
  读者->>服务: 选座位和时段
  服务->>数据库: 写入预约
  alt 没有冲突
    数据库-->>服务: 成功
    服务-->>读者: 预约成功
  else 已被约走
    数据库-->>服务: 违反唯一约束
    服务-->>读者: 提示换一个座位
  end
\`\`\`

## 各阅览室的规则

| 阅览室 | 座位数 | 单次时长 | 提前几天可约 |
|---|---:|---:|---:|
| 一楼 自然科学 | 96 | 4 小时 | 3 |
| 二楼 人文社科 | 120 | 4 小时 | 3 |
| 三楼 静音区 | 48 | 2 小时 | 1 |

![座位图](../static/seat-map.svg)

## 释放时间怎么算

超过开始时间 $t_0$ 十五分钟没有签到，座位自动释放：

$$
t_{\\text{释放}} = t_0 + \\min\\left(15,\\ \\frac{d}{4}\\right)
$$

其中 $d$ 是预约时长，单位分钟。

## 写入的代码

\`\`\`python
try:
    with transaction.atomic():
        return Booking.objects.create(
            user=user, seat=seat, slot_start=slot_start, status="active"
        )
except IntegrityError as err:
    raise SeatTaken(seat) from err
\`\`\`

## 还没做完的

- [x] 同一座位同一时段只能有一个有效预约
- [x] 闭馆日不能预约
- [ ] 候补名单
- [ ] 提醒改成可以自己选时间

> 改动规则前先跑一遍 \`booking/tests/test_race.py\`，它会用 20 个线程抢同一个座位。

${Array.from({ length: 12 }, (_, i) => `### 常见问题 ${i + 1}\n\n${['取消之后能马上再约同一个座位吗？可以，唯一约束只看有效的预约。', '跨午夜的时段算哪一天？按开始时间所在的那天。', '换座位要先取消吗？不用，直接改座位，原来的会同时释放。'][i % 3]}`).join('\n\n')}
`;

const rooms = ['一楼 自然科学', '二楼 人文社科', '三楼 静音区'];
const csv = '日期,阅览室,时段数,最高入座率,平均入座率,备注\n' + Array.from({ length: 84 }, (_, i) => `2026-12-${String(1 + Math.floor(i / 3)).padStart(2, '0')},${rooms[i % 3]},14,${58 + (i * 17) % 40}%,${41 + (i * 13) % 30}%,${i % 9 === 4 ? '"考试周, 延长开放"' : ''}`).join('\n') + '\n';

const html = `<!doctype html><html><head><title>高峰报告</title><link rel="stylesheet" href="style.css"><script>window.top.pwned = 11</script></head>
<body><h1>上周高峰报告</h1><p>周三和周六的最高入座率超过 90%。</p><img src="../static/seat-map.svg" alt="座位图" width="352" onload="window.top.pwned=12">
<table><tr><th>日期</th><th>最高入座率</th></tr><tr><td>周三</td><td>92%</td></tr><tr><td>周六</td><td>95%</td></tr></table>
<p><a href="https://example.com/">完整数据</a></p>${Array.from({ length: 30 }, (_, i) => `<p>第 ${i + 1} 条记录：入座率变化在正常范围内。</p>`).join('')}</body></html>`;

function pdf() {
  const text = 'BT /F1 26 Tf 72 720 Td (Weekly occupancy report) Tj 0 -40 Td /F1 14 Tf (Wednesday 92%   Saturday 95%) Tj ET';
  const parts = ['<< /Type /Catalog /Pages 2 0 R >>', '<< /Type /Pages /Kids [3 0 R] /Count 1 >>', '<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R /Resources << /Font << /F1 5 0 R >> >> >>', `<< /Length ${text.length} >>\nstream\n${text}\nendstream`, '<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>'];
  let out = '%PDF-1.4\n';
  const at = parts.map((p, i) => { const n = out.length; out += `${i + 1} 0 obj\n${p}\nendobj\n`; return n; });
  const xref = out.length;
  return `${out}xref\n0 6\n0000000000 65535 f \n${at.map((n) => `${String(n).padStart(10, '0')} 00000 n \n`).join('')}trailer << /Size 6 /Root 1 0 R >>\nstartxref\n${xref}\n%%EOF\n`;
}
const pdfUrl = () => (location.protocol === 'app-ui:' ? 'app-file://file/sample.pdf' : URL.createObjectURL(new Blob([pdf()], { type: 'application/pdf' })));

const files = new Map();
const put = (path, body) => files.set(path, { mtime: Date.now() - 3600000, rev: 1, ...(typeof body === 'string' ? { format: 'text', text: body } : body) });

put(`${SEAT}/booking/services.py`, services);
put(`${SEAT}/booking/models.py`, `from django.db import models\nfrom django.db.models import Q\n\n\nclass Room(models.Model):\n    name = models.CharField(max_length=40)\n\n\nclass Seat(models.Model):\n    room = models.ForeignKey(Room, on_delete=models.CASCADE)\n    label = models.CharField(max_length=12)\n\n\nclass Booking(models.Model):\n    seat = models.ForeignKey(Seat, on_delete=models.CASCADE)\n    slot_start = models.DateTimeField()\n    status = models.CharField(max_length=12)\n\n    class Meta:\n        constraints = [\n            models.UniqueConstraint(\n                fields=["seat", "slot_start"],\n                condition=Q(status="active"),\n                name="uniq_active_seat_slot",\n            )\n        ]\n`);
put(`${SEAT}/booking/tests/test_race.py`, 'class RaceTest(TransactionTestCase):\n    def test_only_one_booking_wins(self):\n        ...\n');
put(`${SEAT}/booking/migrations/0014_uniq_active_seat_slot.py`, 'class Migration(migrations.Migration):\n    dependencies = [("booking", "0013_room")]\n');
put(`${SEAT}/docs/预约流程.md`, flow);
put(`${SEAT}/docs/errors.md`, '# 错误码\n\n| 错误码 | 含义 |\n|---|---|\n| `seat_taken` | 座位已被约走 |\n| `room_closed` | 当天不开放 |\n');
put(`${SEAT}/docs/不可信示例.md`, EVIL);
put(`${SEAT}/reports/每周入座率.csv`, csv);
put(`${SEAT}/reports/index.html`, html);
put(`${SEAT}/reports/style.css`, 'body { font: 15px/1.6 -apple-system, sans-serif; margin: 32px; color: #1b2728 }\nh1 { font-size: 22px }\ntd, th { padding: 6px 16px 6px 0; text-align: left }\nbody { background: #fff url(https://evil.example/bg.png) }\n');
put(`${SEAT}/reports/高峰说明.pdf`, { format: 'pdf', size: 18200, url: pdfUrl });
put(`${SEAT}/static/seat-map.svg`, { format: 'image', size: 3400, url: () => svgUrl(SHOT) });
put(`${SEAT}/data/archive.zip`, { format: 'other', size: 5242880 });
put(`${SEAT}/data/server.log`, { error: 'too_large', size: 48234567 });
put(`${SEAT}/data/keys.txt`, { error: 'denied', size: 120 });
put(`${SEAT}/data/slow.txt`, { format: 'text', text: '这个文件读得慢一些。\n', delay: 1500 });
put(`${SEAT}/README.md`, '# 图书馆预约\n\n选座、签到、释放都在这里。流程见 docs/预约流程.md。\n');
put(`${SEAT}/manage.py`, '#!/usr/bin/env python\nimport sys\n');
put(`${SEAT}/docs/会议 12:30.md`, '# 十二点半的会\n\n文件名里有冒号和空格。\n');
put('/Users/demo/notes/会议记录.md', '# 会议记录\n\n这个文件不在项目里，点了也能直接打开。\n');
put('/Users/demo/notes/白板.svg', { format: 'image', size: 3400, url: () => svgUrl(SHOT) });
for (const p of PROJECTS.slice(1)) put(`${p.path}/README.md`, `# ${p.name}\n\n演示用的项目说明。\n`);
for (let i = 1; i <= 120; i++) put(`${PROJECTS[5].path}/2026/IMG_${String(i).padStart(4, '0')}.svg`, { format: 'image', size: 2048000 + i * 1000, url: () => svgUrl(SHOT) });

const dirs = () => {
  const all = new Set(PROJECTS.map((p) => p.path));
  for (const path of files.keys()) for (let d = path; (d = d.slice(0, d.lastIndexOf('/')));) all.add(d);
  return all;
};
const byName = (a, b) => (a.kind === b.kind ? a.name.localeCompare(b.name, 'zh') : a.kind === 'dir' ? -1 : 1);
const name = (path) => path.slice(path.lastIndexOf('/') + 1);
const sizeOf = (f) => f.size ?? new Blob([f.text]).size;

function normalize(path) {
  const out = [];
  for (const part of path.replace(/^~(?=\/|$)/, '/Users/demo').split('/')) {
    if (part === '..') out.pop(); else if (part && part !== '.') out.push(part);
  }
  return `/${out.join('/')}`;
}

export const fs = {
  resolve(root, base, path) {
    const tries = /^[/~]/.test(path) ? [path] : [base && `${base}/${path}`, `${root}/${path}`].filter(Boolean);
    for (const full of tries.map(normalize)) {
      const f = files.get(full);
      if (f) return { path: full, name: name(full), kind: 'file', size: sizeOf(f), ...(f.format === 'image' && (full.startsWith(`${root}/`) || (base && full.startsWith(`${base}/`))) ? { url: f.url() } : {}) };
      if (dirs().has(full)) return { path: full, name: name(full), kind: 'dir' };
    }
    return null;
  },
  read(path) {
    const f = files.get(path);
    if (!f) return dirs().has(path) ? { error: 'is_dir' } : { error: 'not_found' };
    if (f.error) return { error: f.error, size: f.size };
    return { delay: f.delay, data: { path, name: name(path), format: f.format, size: sizeOf(f), mtime: f.mtime, rev: String(f.rev), ...(f.text !== undefined ? { text: f.text } : {}), ...(f.url ? { url: f.url() } : {}) } };
  },
  list(path) {
    if (!dirs().has(path)) return { error: 'not_found' };
    const entries = [];
    for (const d of dirs()) if (d.slice(0, d.lastIndexOf('/')) === path) entries.push({ path: d, name: name(d), kind: 'dir' });
    for (const [p, f] of files) if (p.slice(0, p.lastIndexOf('/')) === path) entries.push({ path: p, name: name(p), kind: 'file', size: sizeOf(f) });
    return { entries: entries.sort(byName) };
  },
  search(root, query, limit, dirs = false) {
    const q = query.toLowerCase();
    const hits = [...files.keys()].filter((p) => p.startsWith(`${root}/`) && name(p).toLowerCase().includes(q));
    if (dirs) hits.unshift(...new Set([...files.keys()].filter((p) => p.startsWith(`${root}/`)).map((p) => p.slice(0, p.lastIndexOf('/'))).filter((p) => p !== root && name(p).toLowerCase().includes(q))));
    return { entries: hits.slice(0, limit).map((p) => ({ path: p, name: name(p), kind: files.has(p) ? 'file' : 'dir' })), truncated: hits.length > limit };
  },
  write(path, change) { const f = files.get(path); f.text = change(f.text); f.rev += 1; f.mtime = Date.now(); return String(f.rev); },
  remove(path) { files.delete(path); },
};
