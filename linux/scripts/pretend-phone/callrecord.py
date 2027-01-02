"""Recording a call: the question, a connection that breaks in the middle, the end of the call, quitting the app."""
from callroom import *
app_ = begin("dark")
phone("caller Ana Torres"); phone("answered two"); until(lambda: has("Talk on this computer"), 15); click("Talk on this computer"); until(lambda: has("On this computer"), 12); wait(1)
click("Record"); say("first it says what recording means", until(lambda: has("In many places you must tell the other person first"), 4) and not recordings()); wait(.4); picture("calls-4-question")
click("Record this call"); say("then it records", until(lambda: has("Recording · 0:0") and recordings(), 8)); began = time.time(); wait(4); picture("calls-5-recording")
say("the notification says that too", "Recording" in talking()[1]["body"] and "Stop recording" in talking()[1]["actions"])
pid = int(lines(f"{BOX}/helper.pid")[0]); os.kill(pid, signal.SIGKILL); helper_left = f"{time.time():.2f} {pid} left"; put(f"{BOX}/helper.log", "\n".join(lines(f"{BOX}/helper.log") + [helper_left]) + "\n")
say("the connection breaks: it says so", until(lambda: has("Connecting to the phone again"), 4)); say("and is back by itself", until(lambda: has("On this computer") and runs(), 10)); wait(3)
click("Stop recording"); long = time.time() - began
note = until(lambda: next((n for n in notes.values() if n["title"] == "Call recorded"), None), 8); say("stopped: the file is named, to play or to show", note and "Play" in note["actions"] and "Show in folder" in note["actions"])
files = recordings(); say("one file for the whole call", len(files) == 1 or f"!! {len(files)}"); took = decoded(files[0])
say("as long as it was, but for the break", long - 5 < len(took) / RATE < long + 1.5 and f"{len(took) / RATE:.1f} of {long:.1f} s" or f"!! {len(took) / RATE:.1f} of {long:.1f} s")
db("with the one voice", share(took, MINE), low=-45); db("and the other", share(took, OTHER), low=-45)
say("the call goes on here", has("Back to phone") and runs())
serve("pipewire", "-c", f"{BOX}/echo.conf"); wait(1.5); say("a microphone that hears the loudspeaker", pick("Microphone", "Echo Microphone")); wait(3.5)
ear = Ear("echo", ""); wait(.3); near = share(ear.hears(3), OTHER); ear.p.set_state(Gst.State.NULL); db("the other person's voice is in it", near, low=-45)
db("but they don't hear themselves, or hardly", share(since(f"{BOX}/heard.raw", 3), OTHER) - near, high=-15); say("and back to the other microphone", pick("Microphone", "Same as the system")); wait(1.5)

click("Back to phone"); say("back at the phone, nothing runs there any more", until(lambda: not runs() and has("Talk on this computer"), 6)); wait(.5); db("and nothing is played here", loud(room.hears(1)), high=-70)
say("its microphone was turned on before that", helper("microphone on"))
click("Record"); say("recording alone leaves the phone's microphone alone", until(lambda: has("Recording · 0:0"), 8) and helper("mode 1") and helper("microphone")[-1].endswith("on")); wait(2)
emit("ActionInvoked", GLib.Variant("(us)", (talking()[0], "call-stop-recording"))); say("stopped from the notification", until(lambda: len(recordings()) == 2 and not runs(), 8))
db("both voices came from the phone", loud(decoded(recordings()[-1])), low=-45)

emit("ActionInvoked", GLib.Variant("(us)", (talking()[0], "call-here"))); say("moved here from the notification", until(lambda: has("Back to phone") and has("On this computer"), 10)); click("Record"); until(lambda: has("Recording · 0:0"), 6); wait(2)
phone("hang-up"); say("the call ends: nothing runs, nothing is kept open", until(lambda: not runs() and not has("Back to phone"), 8)); say("and its recording is saved", until(lambda: len(recordings()) == 3 and len([n for n in notes.values() if n["title"] == "Call recorded"]) >= 3, 8))
wait(1); say("the card is gone", not has("Record this call") and "Record" not in buttons())

# ---- Quitting in the middle -----------------------------------------------------------------------------------------
phone("answered two"); until(lambda: has("Talk on this computer"), 12); click("Talk on this computer"); until(lambda: has("On this computer"), 10); click("Record"); until(lambda: has("Recording · 0:0"), 6); wait(2)
app_.terminate(); app_.wait(); say("quitting in the middle: the phone has its microphone, and nothing runs", until(lambda: not runs(), 5) and helper("microphone")[-1].endswith("on"))
say("and the recording is whole", len(recordings()) == 4 and len(decoded(recordings()[-1])) > RATE)
say("nobody and no file is named in the log", not any(w in l for l in lines(f"{OUT}/app.log") for w in ("Ana", "Torres", "Conduit-Call")))
leave()
