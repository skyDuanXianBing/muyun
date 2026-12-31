"""Read-only, host-driven lease on an existing verified cc101 window.
T: open tail, B: previous page, ?: complete appended records. Every returned
row carries its *original* byte position even when the projection is tiny.
"""
import hashlib
import json
import os
import re
import signal
import stat
import struct
import sys

LINE = 16 * 1024 * 1024
PAGE = 512 * 1024
TOOL = 20 * 1024


def row_from(line):
    try:
        row = json.loads(line)
    except (ValueError, RecursionError):
        return None
    if not isinstance(row, dict) or row.get('isSidechain') or row.get('agentId') is not None:
        return None
    if row.get('type')=='attachment':
        return row if attachment(row) else None
    return row if row.get('type') in ('user', 'assistant', 'ai-title') else None


def attachment(row):
    # Claude saves the @-mention as a separate attachment. Only use the
    # embedded copy, never open filename/displayPath from a historical row.
    a=row.get('attachment')
    if not isinstance(a,dict) or not isinstance(a.get('filename'),str): return None
    if not re.fullmatch(r'/ccbt/clipboard/muyun-[a-f0-9]{32}\.(?:png|jpg|webp)',a['filename']): return None
    item=a.get('content')
    if not isinstance(item,dict) or item.get('type')!='image': return None
    f=item.get('file')
    if not isinstance(f,dict) or not isinstance(f.get('base64'),str): return None
    return f['base64']


def output_bytes(part):
    body = part.get('content')
    if isinstance(body, list):
        body = '\n'.join(b['text'] for b in body if isinstance(b, dict) and isinstance(b.get('text'), str))
    if not isinstance(body, str):
        body = '' if body is None else json.dumps(body, ensure_ascii=False, separators=(',',':'), sort_keys=True)
    return body.encode()


def image_size(part):
    if not isinstance(part,dict) or part.get('type')!='image':
        return 0
    source=part.get('source')
    if not isinstance(source,dict) or source.get('type')!='base64':
        return 0
    data=source.get('data')
    if not isinstance(data,str):
        return 0
    return max(0,len(data)*3//4 - (2 if data.endswith('==') else int(data.endswith('='))))


def tool_images(part):
    content=part.get('content')
    result=[]
    count=0
    if isinstance(content,list):
        for index,item in enumerate(content):
            size=image_size(item)
            if size:
                if count<8:
                    result.append([index,size])
                count+=1
    return {'_images':result,'_remaining':max(0,count-8)} if result else {}


def proof(line, info):
    return f'{info.st_dev}:{info.st_ino}:' + hashlib.sha256(line).hexdigest()


def project(row, pos, line, info):
    keep = {k: row[k] for k in ('type', 'sessionId', 'uuid', 'timestamp', 'isMeta', 'aiTitle', 'rowSource', 'isApiErrorMessage', 'willRetry', 'retrying', 'error') if k in row}
    if row['type']=='attachment':
        data=attachment(row)
        keep.update(_proof=proof(line,info),filename=row['attachment']['filename'],
                    originalBytes=len(data)*3//4 - (2 if data.endswith('==') else int(data.endswith('='))))
        return json.dumps([pos,keep],separators=(',',':')).encode()+b'\n'
    msg = row.get('message')
    content = msg.get('content') if isinstance(msg, dict) else None
    user = row['type'] == 'user' and not row.get('isMeta')
    if user and isinstance(content, str) and 'pasted_content' in content:
        content = user_text(content)
    if isinstance(content, list):
        parts = []
        for part in content:
            if not isinstance(part, dict):
                parts.append({})  # preserve the native slot for exact re-reads
                continue
            kind = part.get('type')
            if kind == 'image':
                parts.append({'type':kind, 'originalBytes':image_size(part)})
            elif kind == 'tool_result':
                raw = output_bytes(part)
                parts.append({'type':kind, 'tool_use_id':part.get('tool_use_id'), 'is_error':part.get('is_error'),
                              'content':raw[:TOOL].decode('utf8','ignore'), 'originalBytes':len(raw), '_text':isinstance(part.get('content'),(str,list)), **tool_images(part)})
            elif kind == 'tool_use':
                args = part.get('input')
                if isinstance(args, dict):
                    keys = ('file_path','path','command','cmd','query','pattern','url')
                    if part.get('name') in ('Agent','Task','Bash','TaskUpdate'):
                        keys += ('description','subject','taskId')
                    args = {k: args[k][:1024] for k in keys if isinstance(args.get(k),str)}
                parts.append({'type':kind,'id':part.get('id'),'name':part.get('name'),'input':args})
            elif kind == 'text':
                text = part.get('text')
                if user and isinstance(text,str) and 'pasted_content' in text:
                    text = user_text(text)
                parts.append({'type':kind, 'text':text})
            else:
                parts.append({'type':kind})
        content = parts
        if any(p.get("originalBytes", 0) or p.get("_images") for p in parts):
            keep["_proof"] = proof(line, info)
    keep['message'] = {'content':content}
    if row.get('type') == 'assistant' and isinstance(msg, dict):
        model = msg.get('model')
        if (not row.get('isApiErrorMessage') and not row.get('isMeta') and
                msg.get('stop_reason') != 'error' and isinstance(model, str) and
                re.fullmatch(r'claude-[a-z]+(?:-[0-9]+){1,3}', model)):
            keep['message']['model'] = model
        usage = msg.get('usage')
        keys = ('input_tokens', 'cache_creation_input_tokens', 'cache_read_input_tokens')
        if isinstance(usage, dict) and all(type(usage.get(k)) is int and 0 <= usage[k] < 2**53 for k in keys):
            keep['message']['usage'] = {k: usage[k] for k in keys}
            size = msg.get('context_window_size')
            if type(size) is int and 0 < size < 2**53:
                keep['message']['context_window_size'] = size
    if isinstance(msg,dict) and 'stop_reason' in msg:
        keep['message']['stop_reason']=msg['stop_reason']
    result = row.get('toolUseResult')
    if isinstance(result,dict) and user and isinstance(content,list) and sum(
            part['type']=='tool_result' for part in content)==1:
        def fields(v, keys):
            if not isinstance(v,dict):
                return {}
            return {k:v[k][:256] for k in keys if isinstance(v.get(k),str)}
        data=fields(result, ('taskId','status','backgroundTaskId','agentId'))
        if result.get('success') is True:
            data['success']=True
        if isinstance(result.get('updatedFields'),list):
            data['updatedFields']=[k for k in ('subject','status') if k in result['updatedFields']]
        if 'task' in result:
            data['task']=fields(result['task'],('id','subject'))
        if 'statusChange' in result:
            data['statusChange']=fields(result['statusChange'],('to',))
        for k in ('tasks','newTodos'):
            rows=result.get(k)
            if isinstance(rows,list) and len(rows)<=128:
                data[k]=[fields(t,('id','subject','content','status')) for t in rows]
        if data:
            keep['toolUseResult']=data
    if isinstance(result,dict) and isinstance(result.get('structuredPatch'),list):
        lines = []
        size = 0
        for hunk in result['structuredPatch']:
            if not isinstance(hunk,dict) or not isinstance(hunk.get('lines'),list):
                continue
            for line in hunk['lines']:
                if isinstance(line,str) and size <= TOOL:
                    lines.append(line[:TOOL+1]); size += len(line)+1
            if size > TOOL:
                break
        keep['toolUseResult'] = {'structuredPatch':[{'lines':lines}]}
    return json.dumps([pos,keep],ensure_ascii=False,separators=(',',':')).encode()+b'\n'


def verify(f, sid, cwd):
    f.seek(0)
    while f.tell() < 2*1024*1024:
        line = f.readline(LINE+1)
        if len(line)>LINE:
            raise OverflowError()
        if not line.endswith(b'\n'):
            break
        item = row_from(line)
        if item and item['type'] in ('user','assistant'):
            if item.get('sessionId') != sid or item.get('cwd') != cwd:
                raise ValueError()
            return
    raise ValueError()


def boundary(f, end):
    start = max(0,end-4096)
    f.seek(start)
    return f.read(end-start)


def previous_line(f, end):
    # Find the line beginning, excluding a newline at the cursor itself.
    pos = end - 1
    while pos > 0:
        start = max(0,pos-65536)
        f.seek(start)
        newline = f.read(pos-start).rfind(b'\n')
        if newline >= 0:
            return start + newline + 1
        if end-start > LINE:
            raise OverflowError()
        pos = start
    return 0


def reverse_lines(f, end):
    # Re-read only the range being paged, never retain an entire conversation.
    while end:
        start = max(0, end - 256*1024)
        if start:
            start = previous_line(f, start)
        f.seek(start)
        data = f.read(end-start)
        if len(data) != end-start or not data.endswith(b'\n'):
            raise ValueError()
        pos = len(data)
        while pos:
            lo = data.rfind(b'\n', 0, pos-1) + 1
            if pos-lo > LINE:
                raise OverflowError()
            yield start+lo, data[lo:pos]
            pos = lo
        end = start


def prompt(row):
    if (row.get('type') != 'user' or row.get('isMeta') or row.get('isCompactSummary')
            or row.get('rowSource') not in (None, 'recorded')
            or not isinstance(row.get('message'), dict)):
        return False
    parts = row['message'].get('content')
    return isinstance(parts, str) or (isinstance(parts, list) and any(
        isinstance(p, dict) and p.get('type') in ('text', 'image') for p in parts)
        and not any(isinstance(p, dict) and p.get('type') == 'tool_result' for p in parts))


def rewind_cursor(f, pos, row):
    # Claude appends the replacement prompt as a sibling of the discarded
    # prompt. The parent may be an invisible attachment or turn_duration.
    # Ordinary appends find that parent immediately. Don't infer a rewind
    # from an out-of-order assistant, a tool result or a missing parent.
    if 'parentUuid' not in row or not prompt(row):
        return pos
    parent = row['parentUuid']
    uid = row.get('uuid')
    sid = row.get('sessionId')
    if not uid or not sid or (parent is not None and not isinstance(parent, str)):
        return pos
    sibling = False
    for offset, raw in reverse_lines(f, pos):
        if b'"uuid"' not in raw and b'"compact_boundary"' not in raw:
            continue
        try:
            prev = json.loads(raw)
        except (ValueError, RecursionError):
            return pos
        if not isinstance(prev, dict) or prev.get('isSidechain') or prev.get('agentId') is not None:
            continue
        if prev.get('isCompactSummary') or prev.get('subtype') == 'compact_boundary':
            return pos
        if not prev.get('uuid'):
            continue
        if prev.get('sessionId') != sid or prev['uuid'] == uid:
            return pos
        if parent and prev['uuid'] == parent:
            return offset + len(raw) if sibling else pos
        if 'parentUuid' in prev and prev['parentUuid'] == parent and prompt(prev):
            sibling = True
    return 0 if parent is None and sibling else pos


def older(f, end, info):
    rows = []
    size = 0
    lines = reverse_lines(f, end)
    while end and size < PAGE and len(rows) < 128:
        pos, raw = next(lines)
        end = pos
        row = row_from(raw)
        if row:
            line = project(row, pos, raw, info)
            rows.append(line)
            size += len(line)
            end = rewind_cursor(f, pos, row)
            if end != pos:
                # Jump before publishing a page cursor, including on the
                # very last row. A different process may serve the next page.
                lines = reverse_lines(f, end)
    return end, b''.join(reversed(rows))


def frame(dst, mode, body=b''):
    dst.write(struct.pack('!BQ', mode,len(body)))
    dst.write(body)
    dst.flush()


def serve(root, src, dst, offline=False):
    signal.alarm(10)
    project_name, name, cwd = json.loads(src.readline(32768))
    snapshot = json.loads(src.readline(256)) if offline else None
    if (not project_name or project_name in ('.','..') or '/' in project_name or
            not re.fullmatch(r'[a-f0-9]{8}-(?:[a-f0-9]{4}-){3}[a-f0-9]{12}\.jsonl', name)):
        raise ValueError()
    directory = os.open('/',os.O_RDONLY|os.O_DIRECTORY)
    try:
        for part in (*root,project_name):
            child = os.open(part,os.O_DIRECTORY|os.O_RDONLY|os.O_NOFOLLOW,dir_fd=directory)
            os.close(directory)
            directory = child
        previous = None
        complete = cursor = 0
        while True:
            signal.alarm(30)
            op = src.readline(512)
            original = op.startswith(b'R ')
            if not original and op not in (b'T\n',b'B\n',b'?\n',b'Q\n'):
                break
            signal.alarm(10)
            with os.fdopen(os.open(name,os.O_RDONLY|os.O_NONBLOCK|os.O_NOFOLLOW,dir_fd=directory),'rb') as f:
                info = os.fstat(f.fileno())
                if not stat.S_ISREG(info.st_mode):
                    raise ValueError()
                stamp = info.st_dev,info.st_ino,info.st_size,info.st_mtime_ns,info.st_ctime_ns
                # Separate, one-shot queue evidence. Never consume a transcript
                # page or feed projected display rows to the outcome parser.
                if op == b'Q\n' and previous is None:
                    verify(f,name[:-6],cwd)
                    start = max(0, info.st_size - 1024 * 1024)
                    f.seek(start)
                    data = f.read(info.st_size - start)
                    if start:
                        data = data.partition(b'\n')[2]
                    frame(dst,2,data)
                    break
                if op == b'Q\n': raise ValueError()
                if original:
                    # A separate read-only exec, pinned to the same verified container.
                    verify(f, name[:-6], cwd)
                    pos, index, image, expected, nested, offset, total = json.loads(op[2:])
                    if not (0 <= pos < info.st_size and index >= 0): raise ValueError()
                    f.seek(pos)
                    line = f.readline(LINE+1)
                    if not line.endswith(b'\n') or len(line)>LINE or proof(line,info)!=expected:
                        raise ValueError()
                    row = row_from(line)
                    if not row or row.get('sessionId')!=name[:-6]: raise ValueError()
                    if row['type']=='attachment' and image and nested is None:
                        part={'type':'image','source':{'type':'base64','data':attachment(row)}}
                    else:
                        part = row['message']['content'][index]
                    if nested is not None:
                        if not image or part.get('type')!='tool_result': raise ValueError()
                        part=part['content'][nested]
                    if image and image_size(part):
                        body=part['source']['data'].encode('ascii')
                    elif not image and part.get('type')=='tool_result':
                        raw=output_bytes(part)
                        if len(raw)!=total or not 0<=offset<total: raise ValueError()
                        # Do not send full tool output over Docker for each cursor.
                        end=min(total,offset+65536)
                        while end<total and raw[end]&0xc0==0x80:
                            end-=1
                        body=raw[offset:end]
                    else:
                        raise ValueError()
                    now=os.stat(name,dir_fd=directory,follow_symlinks=False)
                    if (now.st_dev,now.st_ino)!=(info.st_dev,info.st_ino) or now.st_size<info.st_size:
                        raise ValueError()
                    frame(dst,2,body)
                    return
                if offline:
                    verify(f,name[:-6],cwd)
                    end = info.st_size
                    if snapshot is not None:
                        saved, end = snapshot
                        if op!=b'B\n' or list(stamp)!=saved or not 0<end<=info.st_size:
                            raise ValueError()
                    elif op!=b'T\n':
                        raise ValueError()
                    elif not boundary(f,end).endswith(b'\n'):
                        end = previous_line(f,end)
                    cursor,data=older(f,end,info)
                    now=os.stat(name,dir_fd=directory,follow_symlinks=False)
                    if (now.st_dev,now.st_ino,now.st_size,now.st_mtime_ns,now.st_ctime_ns)!=stamp:
                        raise ValueError()
                    prefix=json.dumps([stamp,cursor],separators=(',',':')).encode()+b'\n'
                    frame(dst,3 if cursor else 2,prefix+data)
                    return
                if previous is None:
                    if op!=b'T\n': raise ValueError()
                    verify(f,name[:-6],cwd)
                    complete = info.st_size
                    if not boundary(f,complete).endswith(b'\n'):
                        complete = previous_line(f,complete)
                    cursor = complete
                elif previous != stamp:
                    if (previous[:2]!=stamp[:2] or previous[2]>=stamp[2] or
                            boundary(f,previous[2])!=tail or boundary(f,len(head))!=head):
                        raise ValueError()
                if previous!=stamp:
                    head = boundary(f,min(4096,info.st_size))
                    tail = boundary(f,info.st_size)
                    previous = stamp
                if op==b'?\n':
                    f.seek(complete)
                    data = bytearray()
                    while complete<info.st_size and len(data)<PAGE:
                        line = f.readline(min(info.st_size-complete,LINE+1))
                        if len(line)>LINE: raise OverflowError()
                        if not line.endswith(b'\n'): break
                        row = row_from(line)
                        if row:
                            if row.get('type') == 'user' and 'parentUuid' in row:
                                if rewind_cursor(f, complete, row) != complete:
                                    # Invalidate earlier page anchors and original handles;
                                    # Watch emits session.reset and reopens from the new leaf.
                                    raise ValueError()
                                f.seek(complete + len(line))
                            data.extend(project(row,complete,line,info))
                        complete += len(line)
                    frame(dst,1 if data else 0,data)
                else:
                    cursor,data=older(f,cursor,info)
                    frame(dst,3 if cursor else 2,data)
    except FileNotFoundError:
        frame(dst,4)
    except (ValueError,UnicodeError,KeyError,IndexError,TypeError,AttributeError):
        frame(dst,5)
    except OverflowError:
        frame(dst,6)
    finally:
        os.close(directory)


if __name__=='__main__':
    if sys.argv[1:]==['offline']:
        import socket
        with socket.socket(socket.AF_UNIX,socket.SOCK_DGRAM) as lease:
            lease.sendto(b'.','\0herdr.history')
        serve(('projects',),sys.stdin.buffer,sys.stdout.buffer,offline=True)
    else:
        serve(('home','dev','.claude','projects'),sys.stdin.buffer,sys.stdout.buffer)
