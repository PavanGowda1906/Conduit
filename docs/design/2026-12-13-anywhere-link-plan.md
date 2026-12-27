# Anywhere Link and a scrcpy-grade wireless mirror: research and plan (2026-12-13)

Status (2026-12-16, evening): plan 1.3 reverse-dial QR pairing built and verified live (HANDOFF 10.7h). Earlier status (2026-12-16): Phase 2 spike passed on the V2437 (tap-free capture, background start, live drag; screen
wake added) and Phase 1 BLE finder built and working live (phone found in under a second, addresses in about 3 s).
Same-Wi-Fi bridge scrcpy now arms with no cable (HANDOFF 10.7e), which makes the no-adb mirror an after-reboot
fallback only. Details: HANDOFF 10.7g. Earlier status (2026-12-13, night): Phase 0 built and live on the Mac. Phase 2 spike prep built and unit-tested (live
touch and wheel input, tap-free consent start, encoder retune, decoder fix, stream stats, cable-visit script);
not yet run on the phone. Typing from the Mac keyboard added. Phase 1: BLE wire format built in Rust and Kotlin
(golden-vector tested), radio code not started. Phase 3 not started. Details: HANDOFF 10.7f.

## 0. The ask

Scan the Conduit QR on the Mac once with the phone, and from then on the two connect by themselves on any
network, with a wireless mirror that is as smooth, stable and controllable as scrcpy or vivo Office Kit, and no
way in for anyone who is not the paired Mac.

## 1. What vivo Office Kit really does (summary; details in the git-ignored probe notes)

Read from its own Mac app and logs on 2026-12-13, no traffic decrypted, no vivo code reused:

- **Near connection, full features.** BLE GATT hands the Mac the phone's current IP (or Wi-Fi Direct /
  hotspot credentials), SSDP-style multicast finds it on the same subnet, and a routed "cross-segment" path
  reaches it on another subnet. That day every session was near, cross-network, Wi-Fi Direct off, phone
  Wi-Fi off, cloud unsupported, at an address three hops from the Mac.
- **Cloud connection, reduced features.** vivo account + MQTT push. Its UI code marks mirroring, PC Mode,
  keyboard-mouse sharing and extended screen as unavailable in cloud-only mode, and its text says "try USB
  connection for full services". So it does not mirror across truly different networks either (read from
  code, not exercised).
- **Smoothness comes from vivo's signature** on the phone side (silent capture, input injection, trusted
  displays). scrcpy gets the same class of access through `adb shell`.
- **It tracks.** It ships an event-tracking SDK with an upload queue and reads the Mac's Wi-Fi name.

## 2. Why Conduit's no-adb Wi-Fi mirror feels bad (code diagnosis)

The pipeline is MediaProjection, then MediaCodec H.264, then `FrameKind::Media` frames on the control
session, then VideoToolbox. Concrete causes, worst first:

1. **Touch is not live.** `InputKind` has only `Tap`, `LongPress`, `Swipe`, `Back`, `Home`, `Recents`
   (`MediaWire.kt`). A drag is sent as one straight swipe when the mouse is released, through one
   `dispatchGesture` per event, and each event waits on a main-thread latch. Nothing follows the pointer.
   There is no scroll wheel, no pinch and no keyboard or text input. scrcpy streams every pointer move and key.
2. **A phone tap every session.** MediaProjection consent is asked through `MirrorConsentActivity` each time.
   After a reboot that needs a human at the phone.
3. **Video is tuned for safety, not for looks.** It uses Baseline profile, CBR and an IDR every second
   (`KEY_I_FRAME_INTERVAL = 1`). The picture visibly "breathes" every second, and each IDR is a bitrate spike
   on Wi-Fi. scrcpy uses the encoder's default profile, VBR and a 10 s keyframe interval.
4. **Video shares one TCP connection with everything else.** Files, WebDAV, clipboard and notifications sit
   in the same encrypted stream, so a file transfer or a burst queues behind video and the reverse
   (head-of-line blocking). The kernel's auto-tuned send buffer can also hold hundreds of milliseconds of
   video before the drop-oldest app queue ever sees pressure (to be measured).
5. **The Mac decoder asks for a low-power mode.** `VideoToolboxDecoder.submit` passes
   `._1xRealTimePlayback`, which lets VideoToolbox pick a mode that cannot decode faster than real time:
   wrong for a live stream that must catch up after a burst.
6. **No audio.** MediaProjection can carry app audio (`AudioPlaybackCapture`, API 29+); Conduit does not.
7. **scrcpy, the good path, dies at every reboot.** adbd's TCP port goes away and the phone's only USB-C port
   is used by the Ethernet adapter.

Not a cause: MediaProjection itself. AOSP gives a projection display the same compositor mirroring session
(`ContentRecordingSession`, handled in `DisplayContent`) that scrcpy's hidden `createVirtualDisplay` uses.

**Finding the phone is the first thing that breaks, and it is fixable today.** The "phone behind a router" probe
(HANDOFF 10.7c) sends one datagram with TTL 2 and offers whatever answers. On 2026-12-13 the Mac sat behind
two routers: TTL 1 and TTL 2 answered with routers, and TTL 3 answered with the phone. That is the same
address Office Kit used, and Conduit's TCP 27777 accepted a connection there. So the tunnel, and with it
bridge scrcpy, only needs the probe to look further. QR pairing has the mirror-image problem: the phone must
reach the Mac's pairing listener, and the routers' NAT blocks that direction. Office Kit avoids both by
sending the phone's address over BLE.

## 3. Research results that shape the plan

### 3.1 Without adb (AOSP 14/15/16 source, not yet tested on the V2437)

- **Consent tap can go away for good.** `MediaProjectionPermissionActivity` grants at once, with no dialog,
  when `hasProjectionPermission` is true, which includes `OP_PROJECT_MEDIA == MODE_ALLOWED`. One
  `adb shell appops set com.conduit.companion PROJECT_MEDIA allow` is stored per package in `appops.xml`
  and survives reboots. It also satisfies the `mediaProjection` foreground-service check. On Android 16 it
  exempts the app from "stop capture when the phone locks". droidVNC-NG documents the same grant.
  Still needed: the activity is launched for a result (no dialog shown), and each session uses a fresh token
  (targetSdk 35 forbids reuse). It is always the whole screen, never single-app. The accessibility service is
  bound with `BIND_ALLOW_BACKGROUND_ACTIVITY_STARTS`, so launching from it is allowed from the background.
- **Live touch is possible.** `GestureDescription.StrokeDescription.continueStroke` (API 26) streams a drag
  as chained segments. RustDesk sends one continued segment per pointer move. Rules: segments must start where
  the last ended; a new non-continuing gesture cancels the pending one; never block on completion.
- **Typing is possible without changing keyboards.** The accessibility `InputMethod`
  (`FLAG_INPUT_METHOD_EDITOR`, API 33) gives `commitText`, `sendKeyEvent`, `setSelection`, cut/copy/paste and
  editor actions. `performGlobalAction` covers Back, Home, Recents, notifications, quick settings, lock,
  screenshot, D-pad.
- **Hard limits without adb or root.** Secure (`FLAG_SECURE`) windows are black (scrcpy has the same
  limit). The status-bar capture chip always shows. Android 15+ redacts notifications/OTPs during capture
  unless the user turns on the "Disable screen share protections" developer option (their privacy call).
  There is no `INJECT_EVENTS`, so no hover pointer and no system-wide key injection, and a real finger on the
  phone cancels an injected gesture. Android 16 sensitive views refuse non-tool accessibility services. PC
  Mode needs adb (other apps cannot be launched on an app-owned virtual display).
- **adb after a reboot with Wi-Fi off: no way.** `AdbDebuggingManager` enables Wireless debugging only when
  associated to a Wi-Fi network (no Ethernet or hotspot path). `service.adb.tcp.port` and
  `persist.adb.tls_server.enable` are settable only by init/adbd/system_server (sepolicy neverallow). A
  USB-C port in host mode (Ethernet adapter) cannot carry adb. Shizuku's own guide says to start it again
  after every reboot.
- **scrcpy's encoder for reference:** 8 Mbit/s, VBR (encoder default), encoder-default profile, no B-frames,
  `I_FRAME_INTERVAL` 10 s, `REPEAT_PREVIOUS_FRAME_AFTER` 100 ms, `KEY_PRIORITY` 0, `KEY_LATENCY` 1. Whole
  frames with a 12-byte header, no buffering, newest-frame-wins display. README claims 35-70 ms.

### 3.2 Across networks (published measurements)

- Hole punching succeeds about 70% (libp2p DCUtR, 4.4M attempts) to about 90% (Tailscale, iroh, with
  relays as fallback). Two "hard" (symmetric) NATs need a relay. More than 90% of cellular networks use
  CGNAT. About 40% of CGNATs are endpoint-dependent.
- IPv6 is the escape hatch: India about 79% IPv6-capable, Jio about 97% and IPv6-only on the wire.
  Standards-compliant stateful firewalls let two peers that send to each other at the same time through. It
  is unknown whether Indian carriers filter inbound IPv6: needs a live test. Android tethering passes IPv6
  only to the oldest downstream. The Mac had no global IPv6 at home on 2026-12-13.
- Some third party must carry the first "hello" whenever the devices share no link. Options, least to most
  observable:
  - BitTorrent DHT (BEP 44) under a per-period key derived from the pairing secret, AEAD-encrypted: no
    operator, but nodes see your IP and timing, lookups take seconds, and it looks like BitTorrent.
  - One MQTT or Nostr broker: sees IP, topic and timing, never content.
  - Public STUN: avoidable.
- Nothing free relays 60 fps video. Video relay means a relay the user owns (a home server or VPS).
- Office Kit itself does not mirror in that case (section 1).
- Dependency weight (standalone crate counts): iroh 253, and it pulls `reqwest` + `hyper` (forbidden by
  rule 10). quinn 41-53 (adds ring + rustls, raw public keys supported). str0m 83 with a C build. libp2p 215.
  snow 33. Today `conduit-ffi` is 89.
- "Silent to strangers" needs UDP: WireGuard-style MAC on the first packet, dropped without any reply. TCP can
  never be silent, because the kernel answers SYNs. Stock QUIC answers Initial packets, so a pre-auth knock
  must sit in the socket wrapper in front of it.
- Mobile: keepalive about every 25 s only while a session is active, since a hot LTE radio costs battery.
  Let idle paths die and re-punch on demand. A `connectedDevice` foreground service may use the network in
  Doze.

## 4. Plan, in build order

Principle: the near case is the daily driver (home, office, phone hotspot), so it comes first and needs no
infrastructure. Bridge scrcpy is already the mirror the user wants; the first job is making sure Conduit
always finds the phone, so that path is up whenever adb is armed. The no-adb mirror is the after-reboot path
only, and it is gated by an on-phone spike. The far case is opt-in and honest about what it costs.

### Phase 0: find the phone at any router depth (small, no new permissions)

- Probe TTL 2, 3 and 4, not only 2. Offer every RFC 1918 answer that is not the Mac's own gateway as a
  candidate, after the on-subnet ones, only while the Mac stays behind that gateway. Same rate limits as
  today. v3 auth decides which candidate is the phone; a router that does not run Conduit simply refuses.
- Re-probe on path changes, as today.
- Live check: the current two-router layout, where the phone sits at hop 3.

### Phase 1: find each other in any nearby layout (Office Kit's near connection, privately)

1. **BLE side channel.**
   - Phone: advertises a rotating token = HMAC(pairing key, 15-minute slot), from the `connectedDevice`
     foreground service. GATT server with one characteristic. No bonding (bonded data is readable by every
     app).
   - Mac: CoreBluetooth central (one Bluetooth permission prompt) finds the token and exchanges candidate
     lists both ways, sealed with a key derived from the pairing secret. Candidates are every IPv4/IPv6
     address and the port.
   - The same channel gives presence ("phone is near") and wakes the phone's listener.
   - Bluetooth carries no content.
2. **Candidate racing.** Every candidate from every source is dialled in parallel, and the first
   authenticated v3 session wins. When a better path appears (cable plugged in), the session moves to it.
   Sources: USB, BLE, mDNS, multi-hop probe, last session, QR.
3. **QR pairing that works behind a router (reverse dial).** The QR keeps the Mac's addresses, a one-time
   token and the Mac's key fingerprint.
   - If the phone cannot reach the Mac within a few seconds, it opens a pairing-only listener and publishes
     its addresses over BLE (and multicast).
   - The listener lives at most 120 s, the same as the QR. It accepts exactly one connection, and only one
     that proves the QR token and presents the fingerprint from the QR. It closes right after, success or
     not, and refuses everything else.
   - Outside that window the normal rule holds: the wildcard listener only when Wireless Mode is on and the
     phone is paired.
   **Design as built (2026-12-16):**
   - Roles unchanged (Mac = responder with the QR key, phone = initiator, fingerprint check as
     today); only the TCP direction reverses. The Mac's one serve loop takes accepted *and* dialed
     streams, so one responder, one success and one wrong-proof counter cover both.
   - Trigger: the phone's forward dial fails (connect error, 3 s timeout, or no matching Wi-Fi).
     A developer switch (`settings put global conduit_pair_force_reverse 1`) skips the forward
     dial for live tests.
   - Phone: a pairing listener on the wildcard address, port 0, at most 90 s, LAN peers only
     (`isLanPeer`, F-08). On accept it sends a 16-byte random knock nonce; the dialer must answer
     HMAC-SHA256(knock key, "conduit-pair-knock" || nonce) within 3 s, else the socket closes. A
     wrong answer counts as a guess (3 guesses close the listener); a silent probe does not
     (F-44). After a valid knock the phone sends `PAIR_HELLO` as today. Closed after success.
   - Phone BLE pairing advert (only during that window, only with Nearby devices granted and
     Bluetooth on): same wire format as the paired beacon, keys from the QR token under the salt
     `conduit-ble-pair-v1` (never `BleKeys::derive`, whose salt belongs to paired keys); the sealed
     answer lists the phone's LAN addresses with the pairing listener's port.
   - Mac: while the QR is shown it scans at once for the pairing advert (keys from the same
     token), opens the answer, dials only private IPv4, and answers the knock (key: HKDF of the
     token, salt `conduit-pair-knock-v1`). The QR and `PairingUri` are unchanged, so old phones and
     old Macs simply never take the reverse path.

4. **Less tracking on the LAN.** Replace the stable Bonjour instance name with a rotating one derived from
   the pairing key (unpaired devices see noise).

### Phase 2: the after-reboot mirror (no adb), gated by a spike

**Spike first** (one cable visit, needs approval; plugging the phone into the Mac means unplugging the
Ethernet adapter, so the Mac loses internet for those minutes). On the V2437, check:

1. Does `appops set com.conduit.companion PROJECT_MEDIA allow` start capture with no dialog on OriginOS 6?
2. Does launching the consent activity from the accessibility service work from the background?
3. Do the app-op and the enabled accessibility service survive a reboot and vivo's battery manager?
4. Does a continued-stroke drag feel acceptable on the real screen?

If (1) fails, the zero-tap premise is dead. The fallback is one tap per session, and the plan is
re-discussed before more work.

Then, measure first, change, measure again (Release builds, numbers in `docs/perf/`):

1. **Measurement harness.**
   - Glass-to-glass latency: the phone draws a frame counter, and the Mac logs decode time against the
     phone's clock offset, measured over the control channel.
   - Frame rate under motion, stalls over 200 ms, input-to-photon.
   - Run it for the current H.264 path, and for bridge scrcpy as the target.
2. **One-time "set up once" step over USB.** It runs during the existing zero-touch USB pairing, only after
   the user agrees, and reads each grant back (rule 9):
   - `PROJECT_MEDIA`;
   - the existing `WRITE_SECURE_SETTINGS`;
   - optionally Conduit Input in `enabled_accessibility_services`.
3. **Tap-free start.** Launch from the accessibility service's context with `createConfigForDefaultDisplay()`.
   One virtual display per token; swap encoder surfaces on rotation or bitrate change.
4. **Live input protocol.** New input kinds:
   - pointer down/move/up with an id;
   - scroll (dx, dy);
   - key (Android keycode + meta) and text (UTF-8);
   - global action.

   Phone side:
   - continued strokes, segment = min(elapsed, one frame), lag cap;
   - no main-thread latch;
   - scroll as short swipes;
   - text and keys through the accessibility `InputMethod` (API 33).

   Mac side: coalesce moves to display refresh.
5. **Encoder.**
   - VBR, encoder-default (or High) profile, no B-frames, 10 s IDR;
   - keyframe on loss or request;
   - `max-fps-to-encoder` 60 and intra-refresh where supported (probe `MediaCodecList` and vendor keys on
     the V2437);
   - bitrate adapted from send-queue depth and RTT.
6. **Dedicated media connection.**
   - A second TCP connection bound to the paired session, with its own keys: HKDF from the session secret
     with a per-channel, per-direction label. Never one ChaCha20-Poly1305 key across two connections (nonce
     reuse).
   - Phone socket: `TCP_NODELAY`, a small send buffer and `TCP_NOTSENT_LOWAT` via `Os.setsockoptInt`, so
     frames wait in the droppable app queue, not the kernel.
7. **Mac display path.**
   - Drop `._1xRealTimePlayback`.
   - Newest frame wins (single slot).
   - Enqueue from the VideoToolbox callback, off the main actor.
8. **Audio** (after 1-7). `AudioPlaybackCapture` on the same projection: Opus via MediaCodec, AudioToolbox
   decode, short jitter buffer. Apps that opt out of capture stay silent.
9. **Routing.**
   - Order: usbScrcpy > bridgeScrcpy > new mirror.
   - The new mirror becomes an automatic fallback again only once it meets the targets below. Until then it
     stays manual (the 2026-12-13 decision stands).

Acceptance targets (LAN, Release, V2437):

| Metric | Target |
|---|---|
| Median glass-to-glass | ≤ 80 ms |
| p95 glass-to-glass | ≤ 150 ms |
| Frame rate while scrolling | 60 fps |
| Stalls over 200 ms in 5 minutes | none |
| Drag follows the pointer | yes |
| Typing | works in any text field |
| Taps on the phone after a reboot | zero |

### Phase 3: far away (truly different networks), opt-in, decision-gated

1. **Transport.** UDP with a WireGuard-style pre-auth knock (a 16-byte MAC keyed per pair, checked before
   anything else). QUIC inside it (quinn + rustls raw public keys pinned to the pairing keys): streams for
   control and files, datagrams for video, connection migration when the phone changes networks.
   - Implies the Rust core on Android through UniFFI (one implementation both ends).
2. **Video over the internet.**
   - QUIC datagrams with 10-20% adaptive FEC.
   - At most one NACK, only if it can arrive before the frame's deadline.
   - Delay-based rate control driving the encoder bitrate; BBR or paced sending.
3. **Order of attempts:**
   1. IPv6 direct (simultaneous send);
   2. IPv4 hole punch;
   3. the user's own relay, if set up;
   4. otherwise a clear "too far: plug in or join the same network", never a silent hang.
4. **Signaling.** User's choice, sealed with the pairing key: DHT, one broker, or the user's own relay.
   Default off.
5. **Live test before building.**
   - Phone on Jio, then on Airtel; Mac on another network.
   - Does inbound IPv6 reach the phone, with and without the phone sending first?
   - What NAT type does each side have?

## 5. Security model

- Nothing new listens on the internet unless far mode is on. Far mode is UDP only, behind the knock, so
  strangers get no reply at all.
- **Known residual: TCP 27777 is visible.** On a LAN where Wireless Mode is on and the phone is paired, the
  TCP listener answers SYNs, so a scanner on that network can see the port is open. Nothing past the v3
  handshake is reachable without the paired key. Removing even that visibility means moving LAN traffic to
  the Phase 3 UDP transport too; that is listed, not planned.
- BLE: no bonding, rotating tokens, sealed payloads. A stranger's GATT read returns ciphertext.
- Reverse-dial pairing listener: 120 s, one connection, QR token plus fingerprint, closed right after.
- **One-time grants** (`PROJECT_MEDIA`, accessibility) let Conduit capture and act only when the
  authenticated paired Mac asks.
  - Android's capture chip stays visible.
  - A phone-side switch turns remote control off.
  - Notification/OTP redaction stays on unless the user changes it.
  - Revoke with `appops set com.conduit.companion PROJECT_MEDIA default` or by uninstalling.
- **The accessibility `InputMethod` flag changes the input service's posture.** Today it reads no window
  content. Typing needs `FLAG_INPUT_METHOD_EDITOR`, which reaches the focused text field. Keys and text are
  never logged or stored; the HANDOFF and the service's description must say so.
- The first handshake message a stranger could receive carries only the protocol version, a random nonce, an
  ephemeral public key and the role byte: nothing that identifies the user or the Mac.
- No telemetry, no accounts, no vivo code.

## 6. Decisions only the user can make

1. Phase 2 spike and one-time grants over USB: `PROJECT_MEDIA` app-op and accessibility enablement. Both
   persist across reboots; the cable visit drops the Mac's internet while the adapter is out.
2. Phase 1 permissions: Bluetooth on the Mac ("Conduit uses Bluetooth to find your phone") and "Nearby
   devices" on the phone.
3. Phase 3, only if wanted:
   - an exception to **rule 1**: far-mode signaling is a runtime network call beyond the paired phone. The
     DHT or broker sees IP and timing, never content.
   - an exception to **rule 10**: quinn + rustls, about 40-50 crates.
   - moving the Android protocol to the shared Rust core;
   - choosing the signaling;
   - whether to run an own relay for video when both NATs are hard.
