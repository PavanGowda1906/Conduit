// Mirror & Camera: the phone screen, its camera, PC Mode (with app windows, levels and Game Mode) and Remote
// PC, on the contract only. Video lives in native windows (scrcpy, the PC Mode host); this page sets them up,
// shows their state honestly and stops them. No input goes to the phone from here.

import 'package:flutter/widgets.dart' hide ClipboardStatus;

import '../../bridge/conduit_api.dart';
import '../../core/conduit_env.dart';
import '../../shell/page.dart';
import '../../ui/pixel/controls.dart';
import 'camera_tab.dart';
import 'mirror_tab.dart';
import 'mirror_widgets.dart';
import 'pc_mode_tab.dart';
import 'remote_pc_tab.dart';

enum MirrorSection {
  mirror('Mirror'),
  camera('Camera'),
  pcMode('PC Mode'),
  remotePc('Remote PC');

  const MirrorSection(this.label);
  final String label;
}

class MirrorPage extends StatefulWidget {
  const MirrorPage({super.key});

  @override
  State<MirrorPage> createState() => MirrorPageState();
}

class MirrorPageState extends State<MirrorPage> {
  MirrorSection section = MirrorSection.mirror;
  final consent = RemoteConsent();
  ConduitEnv? _env;

  void show(MirrorSection s) => setState(() => section = s);

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    final env = context.env;
    if (!identical(env, _env)) {
      _env?.remotePc.removeListener(_onRemote);
      _env = env..remotePc.addListener(_onRemote);
    }
  }

  /// A session that ended takes its consent with it.
  void _onRemote() {
    final r = _env?.remotePc.value;
    if (r != null && consent.given && !r.active && (r.phase == MirrorPhase.idle || r.phase == MirrorPhase.error)) consent.reset();
  }

  @override
  void dispose() {
    _env?.remotePc.removeListener(_onRemote);
    consent.dispose();
    super.dispose();
  }

  bool _on(ConduitEnv env, MirrorSection s) => switch (s) {
        MirrorSection.mirror => isLive(env.mirror.value?.phase ?? MirrorPhase.idle),
        MirrorSection.camera => isLive(env.camera.value?.phase ?? MirrorPhase.idle),
        MirrorSection.pcMode => env.pcMode.value?.active ?? false,
        MirrorSection.remotePc => env.remotePc.value?.active ?? false,
      };

  @override
  Widget build(BuildContext context) {
    final env = context.env;
    return ListenableBuilder(
      listenable: Listenable.merge([env.session, env.phones, env.mirror, env.camera, env.pcMode, env.remotePc]),
      builder: (context, _) {
        const title = 'Mirror & Camera';
        if (!env.online) return const ConduitPage(title: title, children: [OfflineState(what: 'mirroring, the camera and PC Mode')]);
        final remote = env.remotePc.value;
        return ConduitPage(
          title: title,
          subtitle: 'The phone screen, its camera and PC Mode open in their own windows on this PC.',
          children: [
            if (remote != null && remote.active) RemotePcBanner(state: remote, consent: consent),
            Align(
              alignment: Alignment.centerLeft,
              child: PixelSegmentedButtons<MirrorSection>(
                options: MirrorSection.values,
                selected: section,
                fillWidth: false,
                label: (s) => _on(env, s) ? '${s.label} · On' : s.label,
                onSelect: show,
              ),
            ),
            switch (section) {
              MirrorSection.mirror => const MirrorTab(),
              MirrorSection.camera => const CameraTab(),
              MirrorSection.pcMode => const PcModeTab(),
              MirrorSection.remotePc => RemotePcTab(consent: consent),
            },
          ],
        );
      },
    );
  }
}
