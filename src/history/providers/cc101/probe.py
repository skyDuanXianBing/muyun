"""Fixed stdin probe, run by isolated Python. No writes, recursive walks or project imports."""
import datetime
import json
import os
import re
import stat
import unicodedata
from contextlib import contextmanager

UUID = re.compile(r'[0-9a-f]{8}-(?:[0-9a-f]{4}-){3}[0-9a-f]{12}\Z')
DIRECTORY = os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW
FILE = os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK
WINDOW = 256 * 1024
LINE = 2 * 1024 * 1024
MAX = 2048
ESC = re.compile(r'(?:\x1b\]|\x9d).*?(?:\x07|\x1b\\|\x9c|$)|(?:\x1b\[|\x9b)[0-?]*[ -/]*[@-~]|\x1b.', re.S)


@contextmanager
def directory(path, parent=None):
    fd = os.open(path, DIRECTORY, dir_fd=parent)
    try:
        yield fd
    finally:
        os.close(fd)


@contextmanager
def tree(parts):
    from contextlib import ExitStack
    with ExitStack() as stack:
        fd = stack.enter_context(directory('/'))
        for part in parts:
            fd = stack.enter_context(directory(part, fd))
        yield fd


def entries(fd, dirs):
    with os.scandir(fd) as it:
        for index, entry in enumerate(it):
            if index >= MAX * 2:
                raise ValueError('inventory limit')
            if (entry.is_dir if dirs else entry.is_file)(follow_symlinks=False):
                yield entry.name


def short(raw):
    chars = (c for c in ESC.sub('', raw[:4096]) if c.isspace() or
             unicodedata.category(c) not in ('Cc', 'Cs') and c not in '\u061c\u200e\u200f\u202a\u202b\u202c\u202d\u202e\u2066\u2067\u2068\u2069\ufeff')
    return ' '.join(''.join(chars).split())[:64]


def sentence(raw):
    fence = False
    for line in raw[:4096].splitlines():
        line = ESC.sub('', line).lstrip().lstrip('>').strip()
        if line.startswith('```'):
            fence = not fence
            continue
        words = line.split()
        if fence or not words or line.startswith(('$ ', '[Pasted', '[Image', '[Attachment')) or words[0] in ('cd','ls','pwd','git','cargo','npm','python','python3','bash','sh','curl','cat','sudo','rg','docker'):
            continue
        text = ' '.join(w for w in words if not w.startswith(('/', '~', '-', './', '../')) and '://' not in w and ':\\' not in w)
        end = re.search(r'[。！？!?]|\.(?=\s|$)', text)
        text = short(text[:end.end()] if end else text)
        if any(c.isalnum() for c in text):
            return text
    return '未命名会话'


def event(line, sid):
    if not line.endswith(b'\n'):
        return {}
    try:
        e = json.loads(line)
    except (ValueError, UnicodeError, RecursionError):
        return {}
    return e if isinstance(e, dict) and e.get('sessionId') == sid else {}


def root_event(e):
    return e.get('type') in ('user', 'assistant') and e.get('isSidechain') is False and not e.get('agentId')


def start(f, sid, s, stop, identity_only):
    f.seek(s['head'])
    limit = min(s['head'] + WINDOW, stop)
    while f.tell() < limit:
        line = f.readline(min(LINE, stop - f.tell()))
        if not line or not line.endswith(b'\n'):
            if len(line) == LINE:
                s.update(head=f.tell(), skip=True, limited=True)
            else:
                s['head_done'] = True  # trailing partial line; revisit on growth
            break
        if s.pop('skip', False):
            s['head'] = f.tell()
            continue
        e = event(line, sid)
        s['head'] = f.tell()
        if not root_event(e):
            continue
        cwd = e.get('cwd')
        if not s['cwd'] and isinstance(cwd, str) and cwd.startswith('/') and len(cwd) <= 4096:
            s['cwd'] = cwd
        if identity_only and s['cwd']:
            break
        if (e.get('type') != 'user' or e.get('isMeta') or e.get('rowSource') == 'local'
                or not isinstance(e.get('message'), dict) or s['first']):
            continue
        value = e['message'].get('content')
        if isinstance(value, list):
            text = next((b.get('text') for b in value if isinstance(b, dict) and b.get('type') == 'text' and isinstance(b.get('text'), str)), None)
            if text is None and any(isinstance(b, dict) and b.get('type') == 'tool_result' for b in value):
                continue
            value = text or ''
        if isinstance(value, str):
            s['first'] = sentence(user_text(value))
        if s['cwd'] and s['first']:
            break


def backwards(f, sid, s):
    # Own lines by their newline byte; overlap the preceding block only for its crossing line.
    hi = s['back']; lo = max(s['floor'], hi - WINDOW)
    f.seek(lo); data = f.read(hi - lo)
    if lo and b'\n' in data:
        span = min(lo, LINE); f.seek(lo - span); prefix = f.read(span)
        idx = prefix.rfind(b'\n')
        if idx >= 0 or span == lo:
            data = prefix[idx+1:] + data
        else:
            data = data.partition(b'\n')[2]; s['limited'] = True
    for line in reversed(data.split(b'\n')[:-1]):
        if len(line) > LINE:
            s['limited'] = True
            continue
        e = event(line + b'\n', sid)
        if e.get('isSidechain') or e.get('agentId'):
            continue
        if not s['got_name'] and e.get('type') == 'ai-title' and isinstance(e.get('aiTitle'), str):
            s.update(name=short(e['aiTitle']), got_name=True)
        if not s['got_time'] and root_event(e) and isinstance(e.get('timestamp'), str):
            try:
                dt = datetime.datetime.fromisoformat(e['timestamp'].replace('Z','+00:00'))
                if dt.tzinfo and 0 < dt.timestamp() < 253402300800:
                    s.update(ms=int(dt.timestamp()*1000), got_time=True)
            except (ValueError, OverflowError):
                pass
        if s['got_name'] and s['got_time']:
            lo = s['floor']; break
    s['back'] = lo


def read_file(fd, filename, prev, steps, identity_only=False, head_only=False):
    sid = filename[:-6]
    with os.fdopen(os.open(filename, FILE, dir_fd=fd), 'rb') as f:
        st = os.fstat(f.fileno())
        if not stat.S_ISREG(st.st_mode):
            return None
        stamp = [st.st_ino, st.st_size, st.st_mtime_ns, st.st_ctime_ns]
        if prev and prev['stamp'] == stamp:
            s = dict(prev)
        elif prev and prev['stamp'][0] == stamp[0] and prev['stamp'][1] < stamp[1] and prev['back'] == prev['floor']:
            s = dict(prev, stamp=stamp, head_done=False, back=stamp[1], floor=prev['stamp'][1], got_name=False, got_time=False)
        else:
            s = dict(stamp=stamp, head=0, back=stamp[1], floor=0, head_done=False, skip=False, cwd='', first='', name='', ms=0, got_name=False, got_time=False, limited=False)
        for _ in range(steps):
            if not s['head_done'] and (not s['cwd'] or not s['first']):
                start(f, sid, s, stamp[1], identity_only)
            if head_only: break
            if identity_only:
                if s['cwd']: break
            elif s['back'] > s['floor']:
                backwards(f, sid, s)
            else:
                break
        return s


def fresh_command(argv, *, other_than=None):
    if not argv or os.path.basename(argv[0]) != b'claude':
        return False
    args = iter(argv[1:])
    named = False
    for arg in args:
        if arg == b'--dangerously-skip-permissions':
            continue
        if arg in (b'--append-system-prompt', b'--model', b'--effort'):
            value = next(args, b'')
            if not value or value.startswith(b'-'): return False
        elif other_than and not named and arg in (b'--resume', b'-r', b'--session-id'):
            # An explicit different UUID is conclusive only while the caller
            # independently verifies the *initial* trust prompt. No prefixes,
            # --continue, search terms, ambiguous flags or inferred defaults.
            sid = os.fsdecode(next(args, b''))
            if not UUID.fullmatch(sid) or sid == other_than:
                return False
            named = True
        elif arg == b'--':
            return all(not text.lstrip().startswith((b'-', b'/')) for text in args)
        else:
            return False
    return True


def foreground_command():
    # Inspect only process identity and launch shape. Never return command lines.
    with directory('/proc') as proc:
        matches = []
        for pid in entries(proc, True):
            if not pid.isdecimal(): continue
            base = '/proc/' + pid
            with open(base + '/comm', 'rb') as f:
                name = f.readline().strip()
            if name not in (b'claude', b'claude-code', b'node'): continue
            with open(base + '/stat', 'rb') as f:
                fields = f.read().rsplit(b') ', 1)[1].split()
            if int(fields[2]) != int(pid) or int(fields[5]) != int(pid):
                return None
            with open(base + '/cmdline', 'rb') as f:
                raw = f.read(131073)
            if len(raw) > 131072 or not raw.endswith(b'\0'):
                return None
            matches.append((base, int(fields[19]), raw[:-1].split(b'\0')))
        return matches[0] if len(matches) == 1 else None


def fresh_process(*, other_than=None):
    proc = foreground_command()
    if proc and fresh_command(proc[2], other_than=other_than):
        return proc[:2]


def excludes_target(projects, target, *, distinct_marker=False, trust_only=False):
    project, filename = target.split('/')
    if project in ('', '.', '..') or not filename.endswith('.jsonl') or not UUID.fullmatch(filename[:-6]):
        return False
    other_than = filename[:-6] if trust_only else None
    process = fresh_process(other_than=other_than)
    if not process: return False
    base, ticks = process
    # A stable, different UUID is stronger than chronology. Only an
    # unnumbered window needs the older-than-process fallback.
    if not distinct_marker and not trust_only:
        with open('/proc/stat') as f:
            boot = next(int(line.split()[1]) for line in f if line.startswith('btime '))
        start = boot * 10**9 + ticks * 10**9 // os.sysconf('SC_CLK_TCK')
    with directory(project, projects) as parent:
        def stamp():
            st = os.stat(filename, dir_fd=parent, follow_symlinks=False)
            if not stat.S_ISREG(st.st_mode) or not st.st_size: raise ValueError()
            return (st.st_dev, st.st_ino, st.st_size, st.st_mtime_ns, st.st_ctime_ns)
        before = stamp()
        if not distinct_marker and not trust_only and max(before[3:]) >= start: return False
        with directory(base + '/fd') as fds:
            for fd in os.listdir(fds):
                opened = os.stat(fd, dir_fd=fds)
                if (opened.st_dev, opened.st_ino) == before[:2]:
                    return False
        return process == fresh_process(other_than=other_than) and before == stamp()


def markers(tmp):
    found = []
    for project in entries(tmp, True):
        with directory(project, tmp) as folder:
            for sid in entries(folder, True):
                if not UUID.fullmatch(sid): continue
                if len(found) >= MAX: raise ValueError('inventory limit')
                st = os.stat(sid, dir_fd=folder, follow_symlinks=False)
                if not stat.S_ISDIR(st.st_mode): raise ValueError('invalid marker')
                found.append((project, sid, st.st_dev, st.st_ino))
    return found


def scratch_id(sid):
    # Observed in Claude Code 2.1.358. This is only a lookup key, not proof
    # of ownership. Different UUIDs can share a decimal directory.
    import hashlib
    digest = hashlib.sha256(sid.encode('ascii')).digest()
    return str(int.from_bytes(digest[:8], 'big') % 10**12)


def scratch_dirs(tmp):
    try:
        with directory('s', tmp) as root:
            found = {}
            for name in entries(root, True):
                if not re.fullmatch('[0-9]{1,12}', name):
                    continue
                with directory(name, root) as folder, directory('scratchpad', folder) as pad:
                    st = os.fstat(pad)
                    found[name] = (st.st_dev, st.st_ino)
                if len(found) > MAX:
                    raise ValueError('too many scratch markers')
            return found
    except FileNotFoundError:
        # An interrupted marker creation must not masquerade as legacy-only.
        if 's' in os.listdir(tmp):
            raise
        return {}


def registered_session():
    # Container PIDs repeat across the shared volume. Never take a sibling's
    # registration, and never use just a PID, a title or a record mtime.
    try:
        with tree(('home','dev','.claude','sessions')) as registry, directory('/proc') as proc:
            matches = []
            for pid in entries(proc, True):
                if not pid.isdecimal():
                    continue
                try:
                    base = '/proc/' + pid
                    with open(base+'/comm','rb') as f:
                        if f.readline().strip() not in (b'claude',b'claude-code',b'node'):
                            continue
                    with open(base+'/stat','rb') as f:
                        fields = f.read().rsplit(b') ',1)[1].split()
                    if int(fields[2]) != int(pid) or int(fields[5]) != int(pid):
                        continue
                    with os.fdopen(os.open(pid+'.json', FILE, dir_fd=registry),'rb') as f:
                        st = os.fstat(f.fileno())
                        if not stat.S_ISREG(st.st_mode) or st.st_size > 65536:
                            continue
                        row = json.loads(f.read(65537))
                    if (isinstance(row,dict) and row.get('pidDomain') == 'linux::'+os.readlink(base+'/ns/pid')
                            and str(row.get('procStart')) == fields[19].decode()
                            and str(row.get('pid',pid)) == pid
                            and isinstance(row.get('sessionId'),str) and UUID.fullmatch(row['sessionId'])):
                        matches.append(row['sessionId'])
                except (OSError,ValueError,IndexError,UnicodeError):
                    continue
            if len(matches)==1:
                return matches[0]
    except OSError:
        pass


def environment_proof(parent, filename, sid, number):
    # A first image may precede this attachment. Skip long non-attachment
    # lines in bounded chunks rather than decoding the image or a tool log.
    expected = '/tmp/claude-1000/s/'+number+'/scratchpad'
    with os.fdopen(os.open(filename, FILE, dir_fd=parent),'rb') as f:
        if not stat.S_ISREG(os.fstat(f.fileno()).st_mode):
            return False
        remaining = 24*1024*1024
        skipping = False
        while remaining:
            line = f.readline(min(remaining, LINE))
            if not line: break
            remaining -= len(line)
            previous, skipping = skipping, not line.endswith(b'\n')
            if skipping or previous or b'"scratchpadDirectory"' not in line:
                continue
            item = event(line,sid)
            a = item.get('attachment')
            if (item.get('type')=='attachment' and not item.get('isSidechain')
                    and not item.get('agentId') and isinstance(a,dict) and a.get('type')=='environment'
                    and isinstance(a.get('snapshot'),dict) and a['snapshot'].get('scratchpadDirectory')==expected):
                return True
    return False


def resume_launch():
    # A resume starts with a throwaway scratchpad before opening the record.
    # Its argv identifies the *initial* session only, never the current one.
    proc = foreground_command()
    if not proc:
        return None
    argv = proc[2]
    for i, arg in enumerate(argv):
        if arg == b'--':
            break
        if arg in (b'--resume', b'-r') and i + 1 < len(argv):
            sid = os.fsdecode(argv[i+1])
            if UUID.fullmatch(sid) and fresh_command(argv[:i]+argv[i+2:]):
                return sid
        if arg in (b'--continue', b'-c') and fresh_command(argv[:i]+argv[i+1:]):
            return 'continue'


def clear_transition(parent, sid, cwd):
    # Only structured lineage and lifecycle events. Neither file mtimes,
    # launch order nor a literal /clear in user input proves a switch.
    with os.fdopen(os.open(sid+'.jsonl', FILE, dir_fd=parent), 'rb') as f:
        st = os.fstat(f.fileno())
        if not stat.S_ISREG(st.st_mode):
            raise ValueError('invalid transition record')
        f.seek(max(0, st.st_size - WINDOW))
        tail = f.read(WINDOW)
        if not tail.endswith(b'\n'):
            raise ValueError('partial transition')
        last = event(tail[:-1].rsplit(b'\n', 1)[-1]+b'\n', sid)
        if not last:
            raise ValueError('unverified transition')
        if last.get('type') == 'cost-state':
            return None
        f.seek(0)
        ancestors = set()
        for line in f.read(WINDOW).splitlines(keepends=True):
            item = event(line, sid)
            if item.get('type') == 'derived-from' and item.get('v') == 1:
                chain = item.get('sessions')
                if isinstance(chain, list):
                    for link in chain:
                        if (not isinstance(link, dict) or link.get('via') != 'clear'
                                or not isinstance(link.get('id'), str) or not UUID.fullmatch(link['id'])):
                            break
                        ancestors.add(link['id'])
            a = item.get('attachment')
            if (ancestors and item.get('type') == 'attachment' and item.get('cwd') == cwd
                    and item.get('isSidechain') is False and not item.get('agentId')
                    and isinstance(a, dict) and a.get('type') == 'hook_success'
                    and a.get('hookEvent') == 'SessionStart' and a.get('hookName') == 'SessionStart:clear'):
                return ancestors
    raise ValueError('no verified clear transition')


def switched_session(parent, cwd, numbers, index):
    ids = set(index.values())
    if not ids or len(ids) > 16:
        raise ValueError('ambiguous scratch markers')
    if len(numbers) != len(ids):
        launch = resume_launch()
        if len(numbers) != len(ids)+1 or (launch != 'continue' and launch not in ids):
            raise ValueError('unexplained scratch marker')
    if len(ids) == 1:
        return next(iter(ids))
    # The parent must have a final cost checkpoint. A /resume back to it
    # appends new events there and checkpoints the child, invalidating this
    # proof even though the original --resume argument remains unchanged.
    active = []
    for sid in ids:
        ancestors = clear_transition(parent, sid, cwd)
        if ancestors is not None:
            if sid in ancestors or not ids - {sid} <= ancestors:
                raise ValueError('unverified clear parent')
            active.append(sid)
    if len(active) != 1:
        raise ValueError('ambiguous clear transition')
    return active[0]


def window_markers(projects, tmp, cwd):
    legacy = markers(tmp)
    numbers = scratch_dirs(tmp)
    if not numbers:
        return legacy, None, numbers
    current = registered_session()
    directory_name = re.sub('[^a-zA-Z0-9]', '-', cwd)
    by_id = {(project,sid):(dev,ino) for project,sid,dev,ino in legacy}
    # A verified process registration takes precedence over record evidence.
    if current and scratch_id(current) not in numbers and not any(s==current for _,s in by_id):
        raise ValueError('registration changed')
    if current and (directory_name,current) in by_id:  # old and new evidence for this process agree
        return [(directory_name,current,*by_id[directory_name,current])],current,numbers
    if current and directory_name not in os.listdir(projects):
        return [(directory_name,current,*numbers[scratch_id(current)])],current,numbers
    index = {}
    with directory(directory_name, projects) as parent:
        for filename in entries(parent,False):
            if not filename.endswith('.jsonl') or not UUID.fullmatch(filename[:-6]):continue
            sid=filename[:-6]
            number=scratch_id(sid)
            if number not in numbers:continue
            if number in index:raise ValueError('scratch collision')
            index[number]=sid
        if current:
            number=scratch_id(current)
            if index.get(number,current)!=current:raise ValueError('scratch collision')
            index={number:current}
        for number,sid in index.items():
            key=(directory_name,sid)
            if key not in by_id and current!=sid and not environment_proof(parent,sid+'.jsonl',sid,number):
                raise ValueError('unverified scratch marker')
            by_id.setdefault(key,numbers[number])
        if not current and len(numbers) > 1:
            if set(by_id) != {(directory_name, sid) for sid in index.values()}:
                raise ValueError('conflicting legacy marker')
            current = switched_session(parent, cwd, numbers, index)
    if not index:
        raise ValueError('unmatched scratch marker')
    chosen=[(p,s,*st) for (p,s),st in by_id.items() if not current or current==s]
    if len(chosen)!=1:raise ValueError('ambiguous session')
    return chosen,current,numbers


def latest_answer(parent, filename, sid):
    # No transcript text leaves the container. Fail closed on a partial or
    # unreadable suffix rather than reviving the previous assistant turn.
    with os.fdopen(os.open(filename, FILE, dir_fd=parent), 'rb') as f:
        st = os.fstat(f.fileno())
        if not stat.S_ISREG(st.st_mode):
            return None
        lo = max(st.st_size - LINE, 0)
        f.seek(lo)
        data = f.read(LINE)
        after = os.fstat(f.fileno())
        if not data.endswith(b'\n') or (after.st_size, after.st_mtime_ns) != (st.st_size, st.st_mtime_ns):
            return None
        if lo:
            data = data.partition(b'\n')[2]
        for line in reversed(data.split(b'\n')[:-1]):
            entry = json.loads(line)
            if not isinstance(entry, dict) or entry.get('sessionId') != sid or not root_event(entry):
                continue
            msg = entry.get('message')
            if (entry['type'] != 'assistant' or not isinstance(msg, dict)
                    or msg.get('stop_reason') not in (None, 'end_turn', 'stop_sequence')
                    or entry.get('isApiErrorMessage') or entry.get('isMeta')):
                return None
            content = msg.get('content')
            prose = isinstance(content, str) and content.strip()
            if isinstance(content, list):
                prose = any(isinstance(b, dict) and b.get('type') == 'text'
                            and isinstance(b.get('text'), str) and b['text'].strip() for b in content)
                if any(isinstance(b, dict) and b.get('type') == 'tool_use' for b in content):
                    return None
            uuid = entry.get('uuid')
            return uuid if prose and isinstance(uuid, str) and UUID.fullmatch(uuid) else None


LEVELS = ('low', 'medium', 'high', 'xhigh', 'max')
MODEL_ECHO = re.compile(
    r'<local-command-stdout>Set model to `([A-Za-z]+ [0-9]+(?:\.[0-9]+)*)`'
    r'(?: for this session only)?(?: with `(low|medium|high|xhigh|max)` effort)?</local-command-stdout>')


def panel_setting(parent, filename, sid):
    """Only for explicit controls reads. Never project messages, API requests or tool schemas."""
    with os.fdopen(os.open(filename, FILE, dir_fd=parent), 'rb') as f:
        st = os.fstat(f.fileno())
        if not stat.S_ISREG(st.st_mode):
            return None
        start = max(0, st.st_size - 2 * LINE)
        f.seek(start)
        tail = f.read(2 * LINE)
        after = os.fstat(f.fileno())
        if (st.st_size, st.st_mtime_ns) != (after.st_size, after.st_mtime_ns):
            return None
    if start:
        tail = tail.partition(b'\n')[2]
    pending = None
    # Model-only receipts supersede the name, not the evidence for the
    # level. Keep the level's source so Rust can compare exact catalog IDs.
    selected = None

    def result(model, level):
        return [selected or model, [model, level] if level else None]

    for raw in reversed(tail.split(b'\n')[:-1]):
        if not raw or len(raw) > LINE:
            continue
        if b'"assistant"' not in raw and b'"user"' not in raw:
            continue
        entry = json.loads(raw)
        if (not isinstance(entry, dict) or entry.get('sessionId') != sid
                or not root_event(entry) or entry.get('isMeta') or entry.get('isApiErrorMessage')):
            continue
        msg = entry.get('message')
        if not isinstance(msg, dict):
            continue
        body = msg.get('content')
        if pending:
            parent_id, choice = pending
            if (entry.get('type') == 'user' and entry.get('uuid') == parent_id
                    and isinstance(body, str) and '<command-name>/model</command-name>' in body):
                model, level = choice
                selected = selected or model
                if level:
                    return result(model, level)
            pending = None
        if entry['type'] == 'assistant':
            if msg.get('stop_reason') == 'error':
                continue
            model = msg.get('model')
            if not isinstance(model, str) or not re.fullmatch(r'claude-[a-z]+(?:-[0-9]+){1,3}', model):
                return [selected, None] if selected else None
            level = next((entry.get(k) for k in ('effort', 'perTurnEffort') if entry.get(k) in LEVELS), None)
            return result(model, level)
        if isinstance(body, str) and (m := MODEL_ECHO.fullmatch(body)) and entry.get('parentUuid'):
            pending = (entry['parentUuid'], [m[1], m[2]])
    return [selected, None] if selected else None


def active_window(projects, tmp, q):
    # Claude creates its UUID directory before the first user message.
    # An absent record is never a session binding. Only the target-specific
    # open preflight can exclude a single, stable, *different* fresh UUID.
    observed, registration, numbers = window_markers(projects,tmp,q.get('cwd',''))
    def stable():
        if not numbers:
            return observed==markers(tmp) and not scratch_dirs(tmp)
        return (observed,registration,numbers)==window_markers(projects,tmp,q['cwd'])
    if q['mode'] == 'fresh':
        if len(observed) != 1 or not fresh_process():
            raise ValueError('not a fresh CLI')
        project, sid, _, _ = observed[0]
        try:
            with directory(project, projects) as parent:
                os.stat(sid + '.jsonl', dir_fd=parent, follow_symlinks=False)
        except FileNotFoundError:
            if stable():
                return project + '/' + sid + '.jsonl'
        raise ValueError('not a blank session')
    result = {}
    target = q.get('target') if q['mode'] == 'running' else None
    for project, sid, _, _ in observed:
        with directory(project, projects) as parent:
            filename = sid + '.jsonl'
            try:
                s = read_file(parent, filename, None, 4, True)
            except FileNotFoundError:
                if not target or len(observed) != 1 or target.endswith('/' + filename):
                    raise
                if excludes_target(projects, target, distinct_marker=True) and stable():
                    try:
                        os.stat(filename, dir_fd=parent, follow_symlinks=False)
                    except FileNotFoundError:
                        return {'excluded': target}
                raise ValueError('unverified candidate')
            if not s or s['cwd'] != q['cwd']:
                raise ValueError('unverified candidate')
            if q['mode'] == 'answer':
                if len(observed) != 1:
                    return {}
                answer = latest_answer(parent, filename, sid)
                if not answer or not stable():
                    return {}
                return {project+'/'+filename: answer}
            key = project+'/'+filename
            previous = q.get('previous')
            prev = previous[1] if previous and previous[0] == key else None
            result[key] = (read_file(parent, filename, prev, 8)
                if q['mode'] == 'live' else None)
            if q['mode'] == 'live' and q.get('panel') is True and result[key]:
                try:
                    result[key]['setting'] = panel_setting(parent, filename, sid)
                except (OSError, ValueError):
                    pass  # An unreadable setting never changes the identity evidence.
    if not observed and target:
        if excludes_target(projects, target) and not markers(tmp):
            return {'excluded': target}
        # The record can be newer than a sibling stuck at startup. This
        # weaker result is NOT an exclusion without the writer's UI proof.
        if excludes_target(projects, target, trust_only=True) and not markers(tmp):
            return {'trust_only': target}
    if (target or numbers) and not stable():
        raise ValueError('changing markers')
    return result if q['mode'] == 'live' else list(result)


def slash_items(cwd):
    # Only read bounded, regular metadata files in the verified window.
    # No command expansion, tools, shell, auth files, or project imports.
    from contextlib import ExitStack
    found = []
    def collect(parts, skill):
        try:
            with tree(parts) as folder:
                for name in entries(folder, skill):
                    if not re.fullmatch(r'[\w-][\w.-]{0,95}', name):
                        continue
                    if not skill and not name.endswith('.md'):
                        continue
                    with ExitStack() as stack:
                        base = stack.enter_context(directory(name,folder)) if skill else folder
                        file = 'SKILL.md' if skill else name
                        try:
                            fd = os.open(file, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK, dir_fd=base)
                        except FileNotFoundError:
                            continue
                        with os.fdopen(fd,'rb') as f:
                            if not stat.S_ISREG(os.fstat(fd).st_mode):
                                continue
                            head = f.read(16384).decode('utf8','ignore').replace('\r\n','\n')
                    fields = {}
                    if head.startswith('---\n'):
                        meta, sep, _ = head[4:].partition('\n---')
                        if not sep: continue
                        for line in meta.splitlines():
                            k, _, v = line.partition(':')
                            if k in ('description','user-invocable','argument-hint','context','hooks','allowed-tools'):
                                fields[k] = v.strip().strip("'\"")
                    if fields.get('user-invocable','').lower()=='false': continue
                    found.append({'name':name if skill else name[:-3],
                        'source':'skill' if skill else 'prompt',
                        'description':fields.get('description','')[:300],
                        'args':fields.get('argument-hint','')[:120],
                        'restricted':any(k in fields for k in ('context','hooks','allowed-tools')) or '!'+chr(96) in head})
                    if len(found)>512: raise ValueError('too many commands')
        except FileNotFoundError:
            pass
    if not cwd.startswith('/') or '..' in cwd.split('/'): raise ValueError('bad cwd')
    for root in [('home','dev'),tuple(p for p in cwd.split('/') if p)]:
        collect(root+('.claude','commands'),False)
        collect(root+('.claude','skills'),True)
    return found


def verify_closed(projects, locator, cwd):
    project, filename = locator.split('/')
    if (not project or project in ('.', '..') or not filename.endswith('.jsonl')
            or not UUID.fullmatch(filename[:-6]) or not cwd.startswith('/')):
        return False
    try:
        with directory(project, projects) as fd:
            header = read_file(fd, filename, None, 1, identity_only=True)
            return bool(header and header['cwd'] == cwd)
    except FileNotFoundError:
        return False


def probe(q):
    if q['mode']=='slash':
        return slash_items(q['cwd'])
    active = q['mode'] in ('running', 'live', 'answer', 'fresh')
    parts = ('projects',) if q['mode'] == 'helper' else ('home','dev','.claude','projects')
    result = {}
    with tree(parts) as projects:
        if q['mode'] == 'helper' and 'closed_record' in q:
            return verify_closed(projects, q['closed_record'], q['cwd'])
        if active:
            with tree(('tmp','claude-1000')) as tmp:
                return active_window(projects, tmp, q)
        items = []
        for project in entries(projects, True):
            with directory(project, projects) as p:
                for filename in entries(p, False):
                    if filename.endswith('.jsonl') and UUID.fullmatch(filename[:-6]):
                        if len(items) >= MAX: raise ValueError('inventory limit')
                        items.append((project, filename))
        if q.get('metadata') is True and q['mode'] == 'helper':
            # No transcript projection or message preview. Only identify the
            # account-relative file, project and native title. mtime is enough
            # to order rows without seeking through assistant/tool output.
            for project, filename in items:
                with directory(project, projects) as p:
                    s = read_file(p, filename, None, 1, identity_only=True)
                    if not s or not s['cwd']:
                        continue
                    with os.fdopen(os.open(filename, FILE, dir_fd=p), 'rb') as f:
                        st = os.fstat(f.fileno())
                        if s['stamp'] != [st.st_ino, st.st_size, st.st_mtime_ns, st.st_ctime_ns]:
                            raise ValueError('changed')
                        f.seek(max(0, st.st_size - 65536))
                        for line in reversed(f.read(65536).split(b'\n')[:-1]):
                            if b'"ai-title"' not in line:
                                continue
                            item = event(line + b'\n', filename[:-6])
                            if (item.get('type') == 'ai-title' and isinstance(item.get('aiTitle'), str)
                                    and not item.get('isSidechain') and not item.get('agentId')):
                                s.update(name=short(item['aiTitle']), got_name=True)
                                break
                    s.update(head_done=True, back=0)
                    result[project+'/'+filename] = s
            return result
        # The desktop shares one volume snapshot across projects. Let its
        # first pass cover more headers without multiplying the tail budget.
        priority = set(q['priority']); budget = 32
        heads = 128 if q.get('desktop') is True else 0
        for project, filename in sorted(items, key=lambda pair:'/'.join(pair) not in priority):
            key = project+'/'+filename; prev = q['previous'].get(key)
            with directory(project, projects) as p:
                # Always inspect the initial head/tail; continue deep title searches only for page candidates.
                steps = int(not prev or not prev['cwd'] or key in priority)
                st = os.stat(filename, dir_fd=p, follow_symlinks=False)
                if prev and prev['stamp'] != [st.st_ino, st.st_size, st.st_mtime_ns, st.st_ctime_ns]: steps = 1
                if prev and prev['back'] == prev['floor'] and (prev['cwd'] and prev['first'] or prev['head_done'] or prev['head'] == st.st_size) and prev['stamp'] == [st.st_ino, st.st_size, st.st_mtime_ns, st.st_ctime_ns]: steps = 0
                steps = min(steps, int(budget > 0)); budget -= steps
                if not steps and heads and (not prev or not prev['cwd'] and not prev['head_done']):
                    heads -= 1
                    s = read_file(p, filename, prev, 1, head_only=True)
                else:
                    s = read_file(p, filename, prev, steps)
                if s is not None: result[key] = s if s != prev else None
        return result
