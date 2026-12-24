"""A stand-in for a phone's adbd behind a slow link, and a player of its "video" through the real adb program.

Run by bridge-bench.sh, in a network namespace of its own: no USB, no network, no phone.
Arguments: round trip (ms), link (Mbit/s), pictures per second, video (kbit/s), mode, [link during a dip (Mbit/s)].
Modes: 0 / 1 = adb straight to the stand-in, without / with adb's burst mode; bridge / paced = through Conduit's
encrypted bridge, without / with its adb pacing.
"""
import asyncio, struct, sys, time, subprocess, os, random
RTT=float(sys.argv[1])/1000; RATE=float(sys.argv[2])*1e6/8; FPS=int(sys.argv[3]); KBIT=int(sys.argv[4]); BURST=sys.argv[5]; SECS=8 if len(sys.argv)>6 else 6; DIP=float(sys.argv[6]) if len(sys.argv)>6 else 0; T0=[0]
A_CNXN,A_OPEN,A_OKAY,A_CLSE,A_WRTE=[struct.unpack('<I',x)[0] for x in (b'CNXN',b'OPEN',b'OKAY',b'CLSE',b'WRTE')]
def msg(c,a,b,d=b''): return struct.pack('<6I',c,a,b,len(d),sum(d)&0xffffffff,c^0xffffffff)+d
class Link:
    "one direction: rate, delay, unlimited buffer (as a phone's socket buffers in a row are)"
    def __init__(s,w): s.w=w; s.q=asyncio.Queue(); s.free=0; asyncio.create_task(s.run())
    def send(s,d):
        now=time.monotonic(); rate=RATE
        if DIP and T0[0] and 2<now-T0[0]<4: rate=DIP*1e6/8
        s.free=max(s.free,now)+len(d)/rate; s.q.put_nowait((s.free+RTT/2,d))
    async def run(s):
        while True:
            t,d=await s.q.get()
            x=t-time.monotonic()
            if x>0: await asyncio.sleep(x)
            s.w.write(d)
feat=''; ups=[]
async def adbd(r,w):
    global feat
    up=Link(w); streams={}
    async def video(host_id,my_id,st):
        size=KBIT*1000//8//FPS; t0=time.monotonic(); n=0
        q=asyncio.Queue()
        T0[0]=t0; held=[0]
        async def server():
            nonlocal n
            # scrcpy: a 12-byte header, then the picture; what adbd has not read waits in the socket.
            while time.monotonic()-t0<SECS:
                due=t0+n/FPS; x=due-time.monotonic()
                if x>0: await asyncio.sleep(x)
                stamp=int(time.monotonic()*1e6); k=int(size*random.uniform(.6,1.4)); n+=1
                if held[0]>208*1024: continue
                held[0]+=k+12
                q.put_nowait(struct.pack('>QI',stamp,k)); q.put_nowait(bytes(k))
            q.put_nowait(None)
        asyncio.create_task(server())
        while True:
            d=await q.get()
            if d is None: up.send(msg(A_CLSE,my_id,host_id)); return
            # adbd reads what is there, up to its largest payload
            while not q.empty() and len(d)<256*1024:
                e=q.get_nowait()
                if e is None: q.put_nowait(None); break
                d+=e
            while (st['asb']<=0) if st['burst'] else (not st['ready']):
                st['ev'].clear(); await st['ev'].wait()
            held[0]-=len(d); st['ready']=False; st['asb']-=len(d)
            up.send(msg(A_WRTE,my_id,host_id,d))
    while True:
        h=await r.readexactly(24); c,a,b,l,_,_=struct.unpack('<6I',h); d=await r.readexactly(l) if l else b''
        async def handle(c=c,a=a,b=b,d=d):
            global feat
            await asyncio.sleep(RTT/2)
            if c==A_CNXN:
                feat=d.decode(errors='replace'); up.send(msg(A_CNXN,0x01000001,1<<20,b'device::ro.product.name=demo;ro.product.model=Demo;ro.product.device=demo;features=shell_v2,cmd,stat_v2,ls_v2'+(b',delayed_ack' if BURST!='phone-no' else b'')))
            elif c==A_OPEN:
                my=len(streams)+1; burst=b>0; streams[my]=st={'ready':True,'asb':b,'burst':burst,'ev':asyncio.Event()}
                up.send(msg(A_OKAY,my,a,struct.pack('<I',32<<20) if burst else b''))
                print('stream burst' if burst else 'stream one at a time',b, file=sys.stderr)
                asyncio.create_task(video(a,my,st)) if b'ctl' not in d else None
            elif c==A_WRTE:
                now=time.monotonic()*1e6
                for i in range(0,len(d)-31,32): ups.append((now-struct.unpack_from('>Q',d,i)[0])/1000)
                up.send(msg(A_OKAY,b,a,struct.pack('<i',len(d)) if streams[b]['burst'] else b''))
            elif c==A_OKAY:
                st=streams.get(b)
                if st:
                    st['ready']=True
                    if d: st['asb']+=struct.unpack('<i',d)[0]
                    st['ev'].set()
        asyncio.create_task(handle())
async def main():
    srv=await asyncio.start_server(adbd,'127.0.0.1',41000,limit=1<<22)
    env=dict(os.environ); 
    if BURST in('0','1'): env['ADB_BURST_MODE']=BURST
    async def adb(*a):
        p=await asyncio.create_subprocess_exec('/t/adb',*a,env=env,stdout=subprocess.PIPE,stderr=subprocess.STDOUT); return (await p.communicate())[0].decode()
    await adb('start-server'); SER='127.0.0.1:41000'; bridge=None
    if BURST in('paced','bridge'):
        e=dict(os.environ,CONDUIT_BENCH_ADBD='41000',CONDUIT_ADB_PACE='on' if BURST=='paced' else 'off')
        bridge=await asyncio.create_subprocess_exec('/b/bridge','serve_for_the_bench','--ignored','--nocapture',env=e,stdout=subprocess.PIPE)
        while True:
            line=(await bridge.stdout.readline()).decode()
            if 'bridge on' in line: SER='127.0.0.1:'+line.split()[-1]; break
    o=await adb('connect',SER)
    await asyncio.sleep(.6)
    port=(await adb('-s',SER,'forward','tcp:0','localabstract:scrcpy_1')).strip()
    if not port.isdigit(): print(o,port); return
    r,w=await asyncio.open_connection('127.0.0.1',int(port),limit=1<<22)
    cport=(await adb('-s',SER,'forward','tcp:0','localabstract:scrcpy_ctl')).strip()
    _,cw=await asyncio.open_connection('127.0.0.1',int(cport))
    async def ctl():
        while True:
            cw.write(struct.pack('>Q',int(time.monotonic()*1e6))+bytes(24)); await asyncio.sleep(.008)
    ctask=asyncio.create_task(ctl())
    late=[]; raw=[]
    try:
        while True:
            t,k=struct.unpack('>QI',await r.readexactly(12)); await r.readexactly(k)
            late.append(time.monotonic()*1000-t/1000); raw.append((t/1e6-T0[0],late[-1]))
    except asyncio.IncompleteReadError: pass
    if DIP:
        by={}
        for a,b in raw: by.setdefault(int(a*2)/2,[]).append(b)
        print('  worst delay per half second:',' '.join(f"{max(v):.0f}" for k,v in sorted(by.items())))
    late.sort(); n=len(late); print(f"rtt {RTT*1000:.0f} ms, link {RATE*8/1e6:.0f} Mbit/s, {FPS} fps {KBIT/1000:.0f} Mbit/s, burst={BURST}: median {late[n//2]:.1f} p95 {late[int(n*.95)]:.1f} worst {late[-1]:.1f} ms (n {n}); host offers delayed_ack: {'delayed_ack' in feat}",flush=True)
    ctask.cancel(); ups.sort(); n=len(ups)
    print(f'  touch to phone: median {ups[n//2]:.1f} p95 {ups[int(n*.95)]:.1f} worst {ups[-1]:.1f} ms (n {n})',flush=True)
    await adb('kill-server')
    if bridge: bridge.kill()
asyncio.run(main())
