#!/usr/bin/env python3
"""The phone's side of a call's sound for calls.py: what conduit-mirror/call-helper does there, without a phone.
Run by the pretend adb as `callphone.py FOLDER`; the caller's voice is FOLDER/other.raw, what the computer sends lands
in FOLDER/heard.raw, and what happens in FOLDER/helper.log. All of it is a made-up sound."""
import os, select, struct, sys, time
box = sys.argv[1]; me = os.getpid()
def log(t):
    with open(f"{box}/helper.log", "a") as f: f.write(f"{time.time():.2f} {me} {t}\n")
def send(kind, body): os.write(1, kind + struct.pack(">H", len(body)) + body)
with open(f"{box}/other.raw", "rb") as f: other = f.read()
with open(f"{box}/helper.pid", "w") as f: f.write(str(me))
log("start"); os.write(1, b"some line of the phone's own\nconduit-call 1\n")
mode, buf, at, begun, last, is_off = 0, b"", 0, time.time(), 0, False
try:
    with open(f"{box}/heard.raw", "ab", buffering=0) as heard:
        while True:
            wait = max(0, begun + at / 48000 - time.time())
            if select.select([0], [], [], wait)[0]:
                got = os.read(0, 65536)
                if not got: break
                buf += got
                while len(buf) >= 3 and len(buf) >= (end := 3 + struct.unpack(">H", buf[1:3])[0]):
                    kind, body, buf = buf[:1], buf[3:end], buf[end:]
                    if kind == b"M": mode = body[0]; log(f"mode {mode}")
                    elif kind == b"Q": log(f"quiet {body[0]}")
                    elif kind == b"V" and mode == 2:
                        heard.write(body); last = time.time()
                        if not is_off: is_off = True; log("microphone off"); send(b"N", b"\1")
            if is_off and (mode != 2 or time.time() - last > 1.5): is_off = False; log("microphone on"); send(b"N", b"\2")
            while begun + at / 48000 <= time.time():
                # 20 ms of the caller, over and over.
                i = at * 2 % (len(other) - 1920); at += 960
                if mode: send(b"O" if mode == 2 else b"B", other[i:i + 1920])
except BrokenPipeError: log("no computer")
if is_off: log("microphone on")
log("left")
