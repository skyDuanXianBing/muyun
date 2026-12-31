"""Synthetic offline extraction tests; no access to Docker or the user's account."""
import json
import os
from pathlib import Path
import runpy
import tempfile
import unittest
from unittest.mock import patch

D = runpy.run_path(str(Path(__file__).with_name('display.py')))
P = runpy.run_path(str(Path(__file__).with_name('probe.py')), init_globals=D)
SID = '00000000-0000-0000-0000-000000000001'
FILE = SID + '.jsonl'


def row(kind, **values):
    return json.dumps({'type':kind, 'sessionId':SID, **values}).encode() + b'\n'


class Extraction(unittest.TestCase):
    def test_offline_inventory_visits_all_projects_without_collecting_message_content(self):
        with tempfile.TemporaryDirectory() as d:
            root = Path(d)
            for i in range(170):
                folder=root/str(i)
                folder.mkdir()
                (folder/FILE).write_bytes(row('user',cwd='/sample/'+str(i),isSidechain=False,
                    message={'content':'private prompt'})+row('ai-title',aiTitle='Sample'))
            (root/'symlink').symlink_to(root/'0')
            def scoped(parts):
                self.assertEqual(parts,('projects',))
                return P['directory'](root)
            with patch.dict(P['probe'].__globals__,tree=scoped):
                answer=P['probe']({'mode':'helper','metadata':True})
            self.assertEqual(len(answer),170)
            self.assertNotIn('private prompt',str(answer))
            self.assertTrue(all(s['name']=='Sample' and s['first']=='' for s in answer.values()))

    def test_panel_setting_newest_verified_root_or_model_pair(self):
        with tempfile.TemporaryDirectory() as d, P['directory'](d) as fd:
            record = Path(d, FILE)
            read = lambda: P['panel_setting'](fd, FILE, SID)
            good = row('assistant', isSidechain=False, message={'model':'claude-example-4'}, effort='high')
            record.write_bytes(good + row('assistant', isSidechain=True, effort='low') +
                               row('api-request', isSidechain=False, effort='low'))
            self.assertEqual(read(), ['claude-example-4',['claude-example-4','high']])
            receipt = row('user', isSidechain=False, parentUuid='cmd',
                          message={'content':'<local-command-stdout>Set model to `Example 3` for this session only with `low` effort</local-command-stdout>'})
            record.write_bytes(good + receipt)
            self.assertEqual(read(), ['claude-example-4',['claude-example-4','high']])
            command = row('user', isSidechain=False, uuid='cmd',
                          message={'content':'<command-name>/model</command-name>'})
            record.write_bytes(good + command + receipt)
            self.assertEqual(read(), ['Example 3',['Example 3','low']])
            plain = receipt.replace(b' with `low` effort', b'')
            back = plain.replace(b'Example 3', b'Example 4')
            record.write_bytes(good + command + plain)
            self.assertEqual(read(), ['Example 3',['claude-example-4','high']])
            record.write_bytes(good + (command + plain + command + back) * 2)
            self.assertEqual(read(), ['Example 4',['claude-example-4','high']])
            record.write_bytes(command + plain)
            self.assertEqual(read(), ['Example 3',None])
            record.write_bytes(good + command + receipt + command + back)
            self.assertEqual(read(), ['Example 4',['Example 3','low']])
            record.write_bytes(command + receipt + row('assistant', isSidechain=False,
                message={'model':'claude-example-3'}, perTurnEffort='medium'))
            self.assertEqual(read(), ['claude-example-3',['claude-example-3','medium']])

    def test_closed_record_checks_only_its_own_identity_and_original_folder(self):
        with tempfile.TemporaryDirectory() as d, P['directory'](d) as fd:
            project = Path(d, 'own')
            project.mkdir()
            record = project / FILE
            record.write_bytes(row('user', cwd='/fixture', isSidechain=False))
            check = P['verify_closed']
            with patch('os.listdir', side_effect=AssertionError('must not list other projects')):
                self.assertTrue(check(fd, 'own/' + FILE, '/fixture'))
                self.assertFalse(check(fd, 'own/' + FILE, '/other'))
                self.assertFalse(check(fd, '../' + FILE, '/fixture'))
                record.write_bytes(row('user', cwd='/fixture', isSidechain=True))
                self.assertFalse(check(fd, 'own/' + FILE, '/fixture'))
                record.unlink()
                self.assertFalse(check(fd, 'own/' + FILE, '/fixture'))

    def test_display_preserves_body_and_unmatched_or_literal_tags(self):
        clean = D['user_text']
        body = '  示例\n\n正文  \n'
        pair = '<pasted_content id="d2b1">\n' + body + '\n</pasted_content id="d2b1">'
        self.assertEqual(clean('\n\n' + pair + '\n'), body)
        self.assertEqual(clean('lead\n' + pair + '\ntail'), 'lead\n' + body + '\ntail')
        self.assertEqual(clean('head\n\n' + pair + '\n\nmiddle\n\n' + pair + '\n\ntail'),
                         'head' + body + 'middle' + body + 'tail')
        for literal in [pair.replace('d2b1','bad',1), pair.split('</')[0], 'x' + pair, pair + 'y',
                        '~~~md\n' + pair + '\n~~~', chr(96)*3 + '\n' + pair + '\n' + chr(96)*3]:
            self.assertEqual(clean(literal), literal)
        with tempfile.TemporaryDirectory() as d, P['directory'](d) as fd:
            Path(d,FILE).write_bytes(row('user',cwd='/sample',isSidechain=False,
                message={'content':[{'type':'text','text':'\n\n'+pair+'\n'}]}))
            self.assertEqual(P['read_file'](fd, FILE, None, 1)['first'],'示例')

    def test_local_commands_do_not_supply_the_first_prompt(self):
        with tempfile.TemporaryDirectory() as d, P['directory'](d) as fd:
            def prompt(text, **extra):
                return row('user', cwd='/sample', isSidechain=False, message={'content':text}, **extra)
            Path(d,FILE).write_bytes(
                prompt('<command-name>/model</command-name>',rowSource='local')+
                prompt('<local-command-stdout>Set model</local-command-stdout>',rowSource='local')+
                prompt('保留真实首句'))
            self.assertEqual(P['read_file'](fd, FILE, None, 1)['first'],'保留真实首句')

    def test_decimal_markers_isolate_shared_volume_and_ignore_foreign_registry(self):
        import hashlib
        number = lambda sid: str(int.from_bytes(hashlib.sha256(sid.encode()).digest()[:8], 'big') % 10**12)
        active = P['active_window']
        with tempfile.TemporaryDirectory() as root:
            data=Path(root,'volume','-sample')
            data.mkdir(parents=True)
            ids=[SID[:-1]+str(i) for i in range(1,6)]
            for i,sid in enumerate(ids):
                n=number(sid)
                marker=Path(root,str(i),'s',n,'scratchpad')
                marker.mkdir(parents=True)
                path='/tmp/claude-1000/s/'+n+'/scratchpad'
                first=row('user',cwd='/sample',isSidechain=False,message={'content':'1'})
                env=row('attachment',attachment={'type':'environment','snapshot':{'scratchpadDirectory':path}})
                (data/(sid+'.jsonl')).write_bytes((first+env).replace(SID.encode(),sid.encode()))
            with P['directory'](data.parent) as projects, patch.dict(active.__globals__,registered_session=lambda:None):
                for i,sid in enumerate(ids):
                    with P['directory'](Path(root,str(i))) as tmp:
                        key='-sample/'+sid+'.jsonl'
                        for mode in ('running','live'):
                            self.assertEqual(list(active(projects,tmp,dict(mode=mode,cwd='/sample'))),[key])
                with P['directory'](Path(root,'0')) as tmp:
                    (Path(root,'0','-sample',SID)).mkdir(parents=True)
                    self.assertEqual(len(active(projects,tmp,dict(mode='live',cwd='/sample'))),1)
                    (Path(root,'0','s',number(ids[1]),'scratchpad')).mkdir(parents=True)
                    with self.assertRaises(ValueError):
                        active(projects,tmp,dict(mode='live',cwd='/sample'))
                    with patch.dict(active.__globals__,registered_session=lambda:ids[1]):
                        self.assertEqual(list(active(projects,tmp,dict(mode='live',cwd='/sample'))),['-sample/'+ids[1]+'.jsonl'])
                with P['directory'](Path(root,'1')) as tmp:
                    (data/(ids[1]+'.jsonl')).write_bytes(first.replace(SID.encode(),ids[1].encode()))
                    with self.assertRaises(ValueError):
                        active(projects,tmp,dict(mode='live',cwd='/sample'))
                    with patch.dict(active.__globals__,scratch_id=lambda _:number(ids[1])):
                        with self.assertRaises(ValueError):
                            active(projects,tmp,dict(mode='live',cwd='/sample'))

    def test_resume_and_clear_without_registration_never_select_by_mtime(self):
        active = P['active_window']
        child = SID[:-1] + '2'
        cwd = '/sample'
        def record(sid, kind, **kw):
            return row(kind, sessionId=sid, cwd=cwd, isSidechain=False, **kw)
        def marker(sid):
            n = P['scratch_id'](sid)
            (tmp/'s'/n/'scratchpad').mkdir(parents=True)
            return record(sid, 'attachment', attachment={'type': 'environment', 'snapshot': {
                'scratchpadDirectory': '/tmp/claude-1000/s/'+n+'/scratchpad'}})
        with tempfile.TemporaryDirectory() as root:
            tmp = Path(root, 'tmp')
            folder = Path(root, 'volume', '-sample')
            folder.mkdir(parents=True)
            parent_file = folder/FILE
            parent_file.write_bytes(marker(SID) + record(SID, 'user', message={'content':'hi'}))
            marker(SID[:-1]+'3')  # pre-resume scratchpad with no file
            argv = [b'claude', b'--resume', SID.encode()]
            with P['directory'](folder.parent) as projects, P['directory'](tmp) as scratch, patch.dict(
                    active.__globals__, registered_session=lambda: None,
                    foreground_command=lambda: ('proc', 7, argv)):
                def check(sid):
                    for mode in ('running', 'live'):
                        q = dict(mode=mode, cwd=cwd)
                        if sid is None:
                            with self.assertRaises(ValueError):
                                active(projects, scratch, q)
                        else:
                            self.assertEqual(list(active(projects, scratch, q)), ['-sample/'+sid+'.jsonl'])
                check(SID)
                argv[-1] = child.encode()
                check(None)
                argv[-1] = SID.encode()
                checkpoint = record(SID, 'cost-state')
                parent_file.write_bytes(parent_file.read_bytes()+checkpoint)
                path = folder/(child+'.jsonl')
                body = (marker(child) + record(child, 'derived-from', v=1,
                        sessions=[{'id':SID, 'via':'clear'}]) + record(child, 'attachment',
                        attachment={'type':'hook_success','hookName':'SessionStart:clear',
                                    'hookEvent':'SessionStart'}) + record(child, 'user',message={'content':'1'}))
                path.write_bytes(body)
                os.utime(parent_file, (2000000000, 2000000000))
                check(child)
                path.write_bytes(body.replace(b'SessionStart:clear', b'SessionStart:resume'))
                check(None)
                path.write_bytes(body.replace(b'"via": "clear"', b'"via": "fork"'))
                check(None)
                path.write_bytes(body + record(child, 'cost-state'))
                parent_file.write_bytes(parent_file.read_bytes()+record(SID,'attachment',
                    attachment={'type':'hook_success','hookName':'SessionStart:resume','hookEvent':'SessionStart'}))
                check(None)
                with patch.dict(active.__globals__, registered_session=lambda: SID):
                    check(SID)

    def test_fresh_command_is_an_allowlist(self):
        launch = [b'claude', b'--dangerously-skip-permissions', b'--append-system-prompt', b'fixture']
        for extra in ([], [b'--', b'hello'], [b'--model', b'model', b'--effort', b'high']):
            self.assertTrue(P['fresh_command'](launch + extra))
        for extra in ([b'-c'], [b'-r'], [b'--continue'], [b'--resume', SID.encode()],
                      [b'--resume=other'], [b'--', b'/resume'], [b'--model', b'-r'], [b'--unknown']):
            self.assertFalse(P['fresh_command'](launch + extra))

    def test_trust_only_requires_fresh_or_explicitly_different_launch(self):
        def allowed(*args):
            return P['fresh_command']([b'claude', *args], other_than=SID)
        other = (SID[:-1] + '2').encode()
        self.assertTrue(allowed())
        for flag in (b'--resume', b'-r', b'--session-id'):
            self.assertTrue(allowed(flag, other))
            self.assertFalse(allowed(flag, SID.encode()))
            self.assertFalse(allowed(flag))
            self.assertFalse(allowed(flag, b'not-an-id'))
            self.assertFalse(allowed(flag, other, b'--resume', SID.encode()))
        for flag in (b'-c', b'--continue', b'--resume='+SID.encode(), b'--unknown'):
            self.assertFalse(allowed(flag))
        self.assertFalse(P['fresh_command']([], other_than=SID))

    def test_unreadable_or_changed_process_never_proves_exclusion(self):
        active = P['active_window']
        q = dict(mode='running', target='p/'+FILE)
        with tempfile.TemporaryDirectory() as root, P['directory'](root) as tmp:
            folder = Path(root, 'data', 'p')
            folder.mkdir(parents=True)
            (folder / FILE).write_bytes(b'fixture')
            base = Path(root, 'fake')
            (base / 'fd').mkdir(parents=True)
            with P['directory'](folder.parent) as projects:
                with patch.dict(active.__globals__, fresh_process=lambda **_:None):
                    self.assertEqual(active(projects, tmp, q), [])
                with patch.dict(active.__globals__, fresh_process=lambda other_than=None: (str(base), 1) if other_than else None):
                    self.assertEqual(active(projects, tmp, q), {'trust_only': q['target']})
                    (base / 'fd' / '3').symlink_to(folder / FILE)
                    self.assertEqual(active(projects, tmp, q), [])
                    (base / 'fd' / '3').unlink()
                ids = iter([None, (str(base), 1), (str(base), 2)])
                with patch.dict(active.__globals__, fresh_process=lambda **_:next(ids)):
                    self.assertEqual(active(projects, tmp, q), [])

    def test_pre_message_directory_is_not_a_record_or_a_global_failure(self):
        query = dict(mode='running', cwd='/sample', target='p/' + FILE)
        active = P['active_window']
        other = SID[:-1] + '2'
        with tempfile.TemporaryDirectory() as root:
            data = Path(root, 'data', 'p')
            mark = Path(root, 'tmp', 'p')
            data.mkdir(parents=True)
            (mark / other).mkdir(parents=True)
            (data / FILE).write_bytes(row('user', cwd='/sample', isSidechain=False))
            def check(proof, q=query):
                with P['directory'](data.parent) as projects, P['directory'](mark.parent) as tmp:
                    with patch.dict(active.__globals__, excludes_target=proof):
                        return active(projects, tmp, q)
            def ok(*_, distinct_marker=False, trust_only=False):
                return distinct_marker
            self.assertEqual(check(ok), {'excluded':query['target']})
            (mark / other).rmdir()
            self.assertEqual(check(ok), [])
            (mark / other).mkdir()
            with self.assertRaises(ValueError): check(lambda *a, **kw: False)
            with self.assertRaises(FileNotFoundError): check(ok, dict(query, mode='live'))
            with self.assertRaises(FileNotFoundError): check(ok, dict(query, target='p/'+other+'.jsonl'))
            def changed(*_, **kwargs):
                (mark / SID).mkdir()
                return True
            with self.assertRaises(ValueError): check(changed)
            with self.assertRaises(FileNotFoundError): check(ok)
            (mark / other).rmdir()
            self.assertEqual(check(ok), [query['target']])
            (mark / SID).rename(mark / other)
            def first_message(*_, **kwargs):
                (data / (other+'.jsonl')).touch()
                return True
            with self.assertRaises(ValueError): check(first_message)

    def test_live_resumes_title_lookup_and_rechecks_marker(self):
        with tempfile.TemporaryDirectory() as root:
            data = Path(root, 'data', 'p')
            data.mkdir(parents=True)
            (Path(root, 'tmp', 'p') / SID).mkdir(parents=True)
            f = data / FILE
            f.write_bytes(row('user', cwd='/sample', isSidechain=False, message={'content':'user'})
                          + row('ai-title', aiTitle='earlier') + row('other', filler='x'*500000)*5)
            key = 'p/'+FILE
            def live(previous):
                with P['directory'](data.parent) as projects, P['directory'](Path(root, 'tmp')) as tmp:
                    return P['active_window'](projects, tmp, dict(mode='live', cwd='/sample', previous=previous))[key]
            first = live(None)
            self.assertGreater(first['back'], 0)
            second = live([key, first])
            self.assertEqual(second['name'], 'earlier')
            with f.open('ab') as stream:
                stream.write(row('ai-title', aiTitle='latest'))
            self.assertEqual(live([key, second])['name'], 'latest')

    def test_answer_anchor_does_not_outlive_the_turn(self):
        with tempfile.TemporaryDirectory() as root:
            data = Path(root, 'data', 'p')
            data.mkdir(parents=True)
            (Path(root, 'tmp', 'p') / SID).mkdir(parents=True)
            f = data / FILE
            def query():
                with P['directory'](data.parent) as projects, P['directory'](Path(root, 'tmp')) as tmp:
                    return P['active_window'](projects, tmp, dict(mode='answer', cwd='/sample'))
            first = row('user', cwd='/sample', isSidechain=False, message={'content':'hello'})
            done = row('assistant', uuid=SID, isSidechain=False, message={'content':[{'type':'text','text':'done'}]})
            f.write_bytes(first + done + row('ai-title', aiTitle='example'))
            self.assertEqual(query(), {'p/'+FILE:SID})
            for suffix in [first, b'{"partial":', row('assistant', isSidechain=False,
                           message={'content':[{'type':'tool_use'}]})]:
                f.write_bytes(first + done + suffix)
                self.assertFalse(query())

    def test_incremental_names_and_activity(self):
        with tempfile.TemporaryDirectory() as d, P['directory'](d) as fd:
            f = Path(d, FILE)
            f.write_bytes(row('user', cwd='/wrong', isSidechain=True) + row('user', cwd='/sample', isSidechain=False, message={'content':[{'type':'tool_result','content':'ignored'}]}) + row('user', cwd='/later', isSidechain=False, timestamp='2026-01-01T00:00:00Z', message={'content':'/task /tmp/sample Please continue. More words.'}) + row('ai-title', aiTitle='older') + row('ai-title', aiTitle='selected') + row('other', filler='x' * 600000) + row('ai-title',sessionId='foreign', aiTitle='wrong') + b'{"partial":')
            def scan(prev, steps):
                return P['read_file'](fd, FILE, prev, steps)
            head = P['read_file'](fd, FILE, None, 1, head_only=True)
            self.assertEqual((head['cwd'],head['first'],head['back']),('/sample','Please continue.',f.stat().st_size))
            s = scan(head, 1)
            self.assertEqual((s['cwd'], s['first'], s['name']), ('/sample','Please continue.',''))
            s = scan(s, 8)
            self.assertEqual((s['name'],s['ms']), ('selected',1767225600000))
            with f.open('ab') as stream: stream.write(b'false}\n' + row('ai-title', aiTitle=''))
            s = scan(s, 1)
            self.assertEqual(s['name'],''); self.assertGreater(s['floor'],0)
            f.write_bytes(row('assistant', cwd='/replaced', isSidechain=False))
            s = scan(s, 1); self.assertEqual((s['cwd'],s['name'],s['floor']),('/replaced','',0))

    def test_sidechain_and_symlinks(self):
        with tempfile.TemporaryDirectory() as d, P['directory'](d) as fd:
            f = Path(d,FILE); f.write_bytes(row('user',cwd='/wrong',isSidechain=True) + row('assistant',cwd='/wrong',agentId='child',isSidechain=False))
            s = P['read_file'](fd, FILE, None, 1); self.assertEqual(s['cwd'],'')
            os.symlink(FILE,Path(d,'link')); os.mkfifo(Path(d,'fifo')); Path(d,'nested').mkdir()
            self.assertEqual(list(P['entries'](fd,False)),[FILE]); self.assertEqual(list(P['entries'](fd,True)),['nested'])
            with self.assertRaises(OSError): P['read_file'](fd,'link',None,1)

if __name__ == '__main__': unittest.main()
