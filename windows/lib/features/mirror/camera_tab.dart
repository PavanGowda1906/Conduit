// Camera tab: pick one of the phone's cameras, start/stop it in its own window, record (finalised and ended by
// stopRecording), and the virtual webcam row, shown only as far as this PC supports it.

import 'package:flutter/widgets.dart' hide ClipboardStatus;

import '../../bridge/conduit_api.dart';
import '../../core/conduit_env.dart';
import '../../shell/page.dart';
import '../../ui/pixel/buttons.dart';
import '../../ui/pixel/surfaces.dart';
import '../settings/settings_widgets.dart';
import 'mirror_widgets.dart';

class CameraTab extends StatefulWidget {
  const CameraTab({super.key});

  @override
  State<CameraTab> createState() => _CameraTabState();
}

class _CameraTabState extends State<CameraTab> {
  List<CameraOption>? _options;
  ConduitFailure? _error;
  String? _cameraId;
  bool _record = false;
  bool _busy = false;
  bool _webcam = false;
  String? _saved;

  @override
  void initState() {
    super.initState();
    _load();
  }

  Future<void> _load() async {
    final env = context.envRead;
    final phone = activePhoneId(env);
    if (phone == null) return setState(() => _error = const ConduitFailure.notPaired());
    try {
      final o = await env.api.cameraOptions(phone);
      if (!mounted) return;
      setState(() {
        _options = o;
        _error = null;
        _cameraId = o.any((c) => c.id == _cameraId) ? _cameraId : (o.isEmpty ? null : o.first.id);
      });
    } on ConduitFailure catch (f) {
      if (mounted) setState(() => _error = f);
    }
  }

  Future<void> _guard(Future<void> Function() f) async {
    if (_busy) return;
    setState(() => _busy = true);
    try {
      await f();
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  Future<void> _start() => _guard(() async {
        final env = context.envRead;
        final phone = activePhoneId(env);
        if (phone == null) return;
        final cam = _options?.where((c) => c.id == _cameraId).firstOrNull;
        setState(() => _saved = null);
        await env.messages.run(() => env.api.startCamera(MirrorRequest(phoneId: phone, mode: MirrorMode.camera, cameraId: cam?.id, cameraFacing: cam?.facing, record: _record)));
      });

  Future<void> _stop(MirrorState c) => _guard(() async {
        final env = context.envRead;
        if (c.recording && c.sessionId != null) {
          // Per the contract this finalises the MP4 and ends the camera session.
          await env.messages.run(() async {
            final path = await env.api.stopRecording(c.sessionId!);
            if (mounted) setState(() => _saved = path);
            env.messages.success(path == null ? 'Camera stopped' : savedCopy(path));
          });
          return;
        }
        await env.messages.run(env.api.stopCamera, done: 'Camera stopped');
      });

  Future<void> _setWebcam(bool on) async {
    final env = context.envRead;
    if (await env.messages.run(() => env.api.setVirtualCameraActive(on), done: on ? 'The phone camera is now a webcam on this PC' : 'Webcam off')) {
      if (mounted) setState(() => _webcam = on);
    }
  }

  @override
  Widget build(BuildContext context) {
    final env = context.env;
    return ListenableBuilder(listenable: env.camera, builder: (context, _) => TwoColumns(left: [_cameraGroup(env)], right: [_webcamGroup(env)]));
  }

  Widget _cameraGroup(ConduitEnv env) {
    final c = env.camera.value;
    if (c == null) return env.camera.error != null ? FailureState(failure: env.camera.error!, onRetry: env.camera.refresh) : const LoadingState(label: 'Reading the camera state…');
    final live = isLive(c.phase);
    final options = _options;
    return SettingsGroup(
      title: 'Camera',
      footer: 'The phone shows its own camera-in-use light while the camera is on. Conduit keeps no picture unless you record, and does not remember which camera was on.',
      rows: [
        StatusHeader(
          icon: 'photo_camera',
          title: 'Phone camera',
          subtitle: 'Shows one of the phone\'s cameras in its own window on this PC.',
          status: c.recording ? 'Recording' : phaseLabel(c.phase),
          tone: c.recording ? ChipTone.error : phaseTone(c.phase),
          highlighted: c.phase == MirrorPhase.running,
        ),
        if (live) ...[
          NoteText(c.phase == MirrorPhase.starting ? 'Opening the camera. The window appears in a moment.' : 'The camera is in the window${c.windowTitle == null ? '' : ' named “${c.windowTitle}”'}.', icon: 'open_in_new'),
          if (c.recording)
            NoteText('Recording${c.recordElapsed == null ? '' : ' · ${formatElapsed(c.recordElapsed!)}'}. Stopping saves the MP4 and closes the camera.', icon: 'fiber_manual_record'),
        ] else if (_error != null)
          FailureLine(_error!.code)
        else if (options == null)
          const NoteText('Reading the phone\'s cameras…')
        else if (options.isEmpty)
          const NoteText('The phone did not list any camera Conduit can open. Some phones keep their cameras to themselves; mirroring still works.', icon: 'info')
        else ...[
          SettingsChoiceRow<String>(
            title: 'Camera',
            options: [for (final o in options) o.id],
            selected: _cameraId ?? options.first.id,
            label: (id) => options.firstWhere((o) => o.id == id).label,
            onSelect: (id) => setState(() => _cameraId = id),
          ),
          SettingsSwitchRow(
            title: 'Record',
            subtitle: 'Records from the moment the camera opens. Saved as an MP4 on this PC.',
            value: _record,
            onChanged: (v) => setState(() => _record = v),
          ),
        ],
        if (c.phase == MirrorPhase.error && c.lastError != null) FailureLine(c.lastError!),
        if (_saved != null) NoteText(savedCopy(_saved!), icon: 'check_circle'),
        ActionRow([
          if (live)
            pill(c.recording ? 'Stop and save' : 'Stop camera', icon: 'stop_circle', role: PillRole.destructive, onPressed: _busy || c.phase == MirrorPhase.stopping ? null : () => _stop(c))
          else ...[
            pill(_record ? 'Start and record' : 'Start camera', icon: _record ? 'fiber_manual_record' : 'play_arrow', role: PillRole.primary, onPressed: _busy || options == null || options.isEmpty ? null : _start),
            if (_error != null) pill('Retry', icon: 'refresh', onPressed: _load),
          ],
        ]),
      ],
    );
  }

  Widget _webcamGroup(ConduitEnv env) {
    final supported = env.capabilities.virtualCameraSupported;
    return SettingsGroup(title: 'Webcam', rows: [
      SettingsSwitchRow(
        title: 'Use the phone as a webcam',
        subtitle: 'Video calls on this PC can pick “Conduit camera”. The phone shows that its camera is on the whole time.',
        value: supported && _webcam,
        enabled: supported,
        disabledReason: 'Not available on this PC. A virtual webcam needs Windows 11 and a Conduit build that includes it.',
        onChanged: _setWebcam,
      ),
    ]);
  }
}
