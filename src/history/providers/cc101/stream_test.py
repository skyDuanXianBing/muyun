"""Read-only framing fixtures, no Docker/account. Optional 300 MiB sample."""
import json
import os
from pathlib import Path
import struct
import subprocess
import sys
import tempfile
import time
import unittest

SID = '10000000-0000-0000-0000-000000000001'


def message(uid, body, role='user', sid=SID):
    return json.dumps({'type':role,'uuid':uid,'cwd':'/fixture','sessionId':sid,
                       'message':{'content':body}},ensure_ascii=False,separators=(',',':')).encode()+b'\n'


def linked(uid, parent, text='1', role='user', **flags):
    obj = json.loads(message(uid, text, role))
    return json.dumps({**obj, 'parentUuid':parent, 'isSidechain':False, **flags}).encode()+b'\n'


class StreamTest(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        root = Path(tmp.name).resolve()
        folder = root/'project'
        folder.mkdir()
        self.file = folder/(SID+'.jsonl')
        code = ('import sys;from display import user_text;import stream;stream.user_text=user_text;'
                'stream.serve(sys.argv[1:],sys.stdin.buffer,sys.stdout.buffer)')
        self.child = subprocess.Popen([sys.executable,'-B','-c',code,*root.parts[1:]],
                                     cwd=Path(__file__).parent,stdin=subprocess.PIPE,stdout=subprocess.PIPE)
        self.child.stdin.write(json.dumps(['project',self.file.name,'/fixture']).encode()+b'\n')

    def tearDown(self):
        self.child.stdin.close()
        self.child.stdout.close()
        self.assertEqual(self.child.wait(timeout=3),0)

    def poll(self,op,expected=None):
        self.child.stdin.write(op.encode()+b'\n')
        self.child.stdin.flush()
        mode,n=struct.unpack('!BQ',self.child.stdout.read(9))
        if expected is not None:
            self.assertEqual(mode,expected)
        data=self.child.stdout.read(n)
        return mode,[json.loads(line) for line in data.splitlines()]

    def test_rewind_rebuilds_only_confirmed_main_prompt_siblings(self):
        head = linked('first', None) + linked('answer', 'first', 'ok', 'assistant')
        anchor = linked('hook', 'answer', role='system', subtype='turn_duration')
        old = (linked('old', 'hook') + linked('tool', 'old', [{'type':'tool_use'}], 'assistant')
               + linked('result', 'tool', [{'type':'tool_result'}]) + linked('next', 'result'))
        other = linked('replacement', 'hook', [{'type':'image'}, {'type':'text','text':'1'}])
        final = linked('final', 'hook', rowSource='recorded')
        self.file.write_bytes(head+anchor+old+other+final)
        rows = self.poll('T', 2)[1]
        self.assertEqual([r['uuid'] for _,r in rows], ['first','answer','final'])
        self.assertEqual(rows[-1][0], len(head+anchor+old+other))
        self.assertEqual(self.file.read_bytes(), head+anchor+old+other+final)

    def test_rewind_invalidates_subscribed_page_only_on_complete_prompt(self):
        self.file.write_bytes(linked('first',None)+linked('old','first'))
        self.poll('T',2)
        with self.file.open('ab') as f:
            f.write(linked('new','first')[:-1])
        self.poll('?',0)
        with self.file.open('ab') as f:
            f.write(b'\n')
        self.poll('?',5)

    def test_rewind_skips_sibling_across_chunks_and_page_boundary(self):
        prefix = linked('first',None)
        suffix = linked('second','first')
        for i in range(127):
            suffix += linked(str(i),'second',role='assistant')
        self.file.write_bytes(prefix+linked('old','first','x'*600000)+suffix)
        self.assertEqual(self.poll('T',3)[1][0][1]['uuid'],'second')
        self.assertEqual([r['uuid'] for _,r in self.poll('B',2)[1]],['first'])

    def test_parallel_tools_compaction_and_non_prompts_do_not_prune(self):
        data = (linked('first',None)+linked('a','first',role='assistant')
                +linked('b','first',role='assistant')+linked('t','a',[{'type':'tool_result'}])
                +linked('r','a',[{'type':'tool_result'}])+linked('old','r')
                +linked('agent','r',agentId='a')+linked('sub','r',isSidechain=True)
                +linked('meta','r',isMeta=True)+linked('local','r',rowSource='local')
                +linked('summary','r',isCompactSummary=True)+linked('current','r')
                +linked('after','unknown')+linked('unknown2','unknown'))
        self.file.write_bytes(data)
        self.assertEqual([r['uuid'] for _,r in self.poll('T',2)[1]],
                         ['first','a','b','t','r','old','meta','local','summary','current','after','unknown2'])

    def test_queue_tail_is_verified_bounded_and_independent_of_page_frames(self):
        last = message('last','done','assistant')
        self.file.write_bytes(message('a','first')+message('big','x'*(1024*1024+30))+last)
        self.assertEqual(self.poll('Q',2)[1],[json.loads(last)])

    def test_stop_marker_keeps_its_provenance_in_history_and_live_frames(self):
        text = '[Request interrupted by user]'
        def stop(uid):
            row = json.loads(message(uid, [{'type':'text','text':text}]))
            return json.dumps({**row,'rowSource':'harness'}).encode()+b'\n'
        self.file.write_bytes(message('a','first')+stop('old'))
        old = self.poll('T')[1]
        with self.file.open('ab') as f:
            f.write(stop('new'))
        for uid, rows in (('old',old),('new',self.poll('?')[1])):
            row = rows[-1][1]
            self.assertEqual((row['uuid'],row['rowSource']),(uid,'harness'))
            self.assertEqual(row['message']['content'],[{'type':'text','text':text}])

    def test_queue_tail_rejects_a_different_session(self):
        self.file.write_bytes(message('a','first',sid='another'))
        self.poll('Q',5)

    def test_offline_cursor_survives_process_exit_but_not_replacement(self):
        def page(op,cursor=None,folder='/fixture'):
            code = ('import sys;from display import user_text;import stream;stream.user_text=user_text;'
                    'stream.serve(sys.argv[1:],sys.stdin.buffer,sys.stdout.buffer,offline=True)')
            args = [sys.executable,'-B','-c',code,*self.file.parents[1].parts[1:]]
            request = json.dumps(['project',self.file.name,folder])+'\n'+json.dumps(cursor)+'\n'+op+'\n'
            raw = subprocess.check_output(args,cwd=Path(__file__).parent,input=request.encode(),timeout=3)
            mode,n=struct.unpack('!BQ',raw[:9])
            self.assertEqual(n,len(raw)-9)
            return mode,[json.loads(line) for line in raw[9:].splitlines()]
        self.file.write_bytes(b''.join(message(str(i),'sample') for i in range(145)))
        mode,data=page('T')
        self.assertEqual((mode,len(data)),(3,129))
        cursor=data[0]
        mode,older=page('B',cursor)
        self.assertEqual((mode,len(older)),(2,18))
        self.assertEqual([r['uuid'] for _,r in older[1:]+data[1:]],[str(i) for i in range(145)])
        self.assertEqual(page('T',folder='/wrong')[0],5)
        replacement=self.file.with_suffix('.tmp')
        replacement.write_bytes(self.file.read_bytes())
        os.replace(replacement,self.file)
        self.assertEqual(page('B',cursor)[0],5)

    def test_append_replace_and_eof(self):
        first=message('a','first')
        self.file.write_bytes(first)
        self.assertEqual(self.poll('T',2)[1][0][0],0)
        self.poll('?',0)
        body='one\n'+'长'*3000
        paste='\n\n<pasted_content id="d2b1">\n'+body+'\n</pasted_content id="d2b1">\n'
        raw=message('b',paste)
        with self.file.open('ab') as output:output.write(raw[:71])
        self.poll('?',0)
        with self.file.open('ab') as output:output.write(raw[71:])
        pos,row=self.poll('?',1)[1][0]
        self.assertEqual(pos,len(first))
        self.assertEqual(row['message']['content'],body)
        self.assertEqual(self.file.read_bytes(),first+raw)
        twin=self.file.with_suffix('.new')
        twin.write_bytes(first+raw+b'\n')
        os.replace(twin,self.file)
        self.poll('?',5)

    def test_model_is_bounded_assistant_metadata_only(self):
        rows=[]
        for i,(role,model) in enumerate([('user','claude-sonnet-4-6'),('assistant','claude-opus-5-6'),('assistant','not-a-model/private')]):
            row=json.loads(message(str(i),'text',role))
            row['message']['model']=model
            rows.append(json.dumps(row).encode()+b'\n')
        self.file.write_bytes(b''.join(rows))
        result=self.poll('T',2)[1]
        self.assertEqual([r['message'].get('model') for _,r in result],[None,'claude-opus-5-6',None])

    def test_usage_projects_only_exact_input_components(self):
        row = json.loads(message('u','reply','assistant'))
        allowed = dict(input_tokens=31,cache_creation_input_tokens=55,cache_read_input_tokens=78)
        row['message']['usage'] = dict(allowed, output_tokens=4,other='private')
        self.file.write_bytes(json.dumps(row).encode()+b'\n')
        data = self.poll('T',2)[1][0][1]
        self.assertEqual(data['message']['usage'],allowed)
        self.assertNotIn('private',str(data))

    def test_old_output_and_patch_budget_is_preserved(self):
        # Exactly the previous 20 KiB (including UTF-8) must still fit.
        text = '长'*6826 + 'ok'
        self.assertEqual(len(text.encode()),20480)
        row = json.loads(message('out',[{'type':'tool_result','tool_use_id':'id','content':text}]))
        row['toolUseResult'] = {'structuredPatch':[{'lines':['+'+text[1:]]}]}
        self.file.write_bytes(json.dumps(row,ensure_ascii=False).encode()+b'\n')
        projected=self.poll('T',2)[1][0][1]
        self.assertEqual(projected['message']['content'][0]['content'],text)
        self.assertEqual(projected['toolUseResult'],row['toolUseResult'])

    def original(self, target, index=0, *, image=True, mode=2, nested=None, offset=0, total=1):
        pos,row=target
        args=[pos,index,image,row['_proof'],nested,offset,total]
        self.child.stdin.write(b'R '+json.dumps(args).encode()+b'\n')
        self.child.stdin.flush()
        received,n=struct.unpack('!BQ',self.child.stdout.read(9))
        self.assertEqual(received,mode)
        return self.child.stdout.read(n)

    def test_nested_photo_uses_the_exact_call_and_slot(self):
        photo={'type':'image','source':{'type':'base64','data':'YQ=='}}
        other={'type':'image','source':{'type':'base64','data':'Yg=='}}
        self.file.write_bytes(message('photo',[photo,{'type':'tool_result','content':[photo,other]}]))
        target=self.poll('T',2)[1][0]
        parts=target[1]['message']['content']
        self.assertEqual(parts[0]['originalBytes'],1)
        self.assertEqual(parts[1]['_images'],[[0,1],[1,1]])
        self.assertNotIn('Yg==',str(parts))
        self.assertEqual(self.original(target,1,nested=1),b'Yg==')

    def test_output_utf8_boundary(self):
        self.file.write_bytes(message('out',[{'type':'tool_result','content':'长'*30000}]))
        target=self.poll('T',2)[1][0]
        self.assertEqual(self.original(target,image=False,total=90000),('长'*21845).encode())

    def test_output_next_cursor_has_no_duplicate_prefix(self):
        self.file.write_bytes(message('out',[{'type':'tool_result','content':'长'*21845+'收尾'}]))
        target=self.poll('T',2)[1][0]
        self.assertEqual(self.original(target,image=False,offset=65535,total=65541),'收尾'.encode())

    def test_original_rejects_replaced_inode_even_with_same_bytes(self):
        self.file.write_bytes(message('out',[{'type':'tool_result','content':'long'}]))
        target=self.poll('T',2)[1][0]
        twin=self.file.with_suffix('.new')
        twin.write_bytes(self.file.read_bytes())
        os.replace(twin,self.file)
        self.assertEqual(self.original(target,image=False,mode=5,total=4),b'')

    def test_missing(self):
        self.poll('T',4)

    def test_wrong_identity(self):
        self.file.write_bytes(message('a','text',sid='another'))
        self.poll('T',5)

    def test_projection_and_backward_cursor_are_independent_of_append(self):
        body='x'*1024*1024
        with self.file.open('wb') as f:
            for i in range(129):f.write(message(i,'ok'))
            f.write(message('image',[{'type':'image','source':{'type':'base64','data':body}},{'type':'tool_result','content':body}]))
        rows=self.poll('T',3)[1]
        image,tool=rows[-1][1]['message']['content']
        self.assertEqual(image['originalBytes'],len(body)*3//4)
        self.assertNotIn('source',image)
        self.assertEqual(len(tool['content']),20480)
        self.assertEqual(tool['originalBytes'],len(body))
        with self.file.open('ab') as f:f.write(message('append','new'))
        self.assertEqual(self.poll('?',1)[1][0][1]['uuid'],'append')
        older=self.poll('B',2)[1]
        self.assertEqual([row['uuid'] for _,row in older+rows],list(range(129))+['image'])
        self.poll('?',0)

    @unittest.skipUnless(os.getenv('HERDR_LONG_FIXTURE'),'300 MiB synthetic timing')
    def test_large(self):
        payload='x'*(128*1024)
        count=2400
        with self.file.open('wb') as f:
            for i in range(count):f.write(message(str(i),[{'type':'image','source':{'data':payload}},{'type':'text','text':'ok'}]))
        start=time.monotonic()
        mode,rows=self.poll('T',3)
        elapsed=time.monotonic()-start
        self.assertLess(elapsed,1)
        while mode==3:
            mode,prev=self.poll('B')
            rows=prev+rows
        self.assertEqual([r['uuid'] for _,r in rows],[str(i) for i in range(count)])
        print('cc101 bytes',self.file.stat().st_size,'open_ms',round(elapsed*1000),'rows',len(rows))


if __name__=='__main__':
    unittest.main()
