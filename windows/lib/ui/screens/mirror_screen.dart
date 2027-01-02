// Port of UI/MirrorCameraView.swift (docs/mac-design-spec.md "Mirror & Camera"): Screen Mirror, PC
// Mode and the upright Phone Camera, powered by ScrcpySessionManager and CameraController.
//
// Windows differences: the renderer is Direct3D, there is no Wi-Fi H.264 fallback (Wi-Fi needs
// Wireless scrcpy). PC Mode's settings live under the Mac key `conduit.pcMode.options`; the session
// itself is lib/pcmode.

import 'package:flutter/widgets.dart';
import 'package:screen_retriever/screen_retriever.dart';

import '../../app/env.dart';
import '../../pcmode/pc_mode_core.dart' show PcModePhase;
import '../../pcmode/pc_mode_taskbar_controller.dart' show PcModeTaskbarController;
import '../../scrcpy/camera_controller.dart';
import '../../scrcpy/pc_mode_settings.dart';
import '../../scrcpy/scrcpy_config.dart';
import '../../scrcpy/stream_route.dart';
import '../../theme/pixel_icon.dart';
import '../../theme/pixel_theme.dart';
import '../../theme/typography.dart';
import '../pixel/buttons.dart';
import '../pixel/controls.dart';
import '../pixel/surfaces.dart';
import '../shell/nav_pill.dart';
import 'mirror/camera_recording_panel.dart';

class MirrorScreen extends StatelessWidget {
  const MirrorScreen({super.key});

  @override
  Widget build(BuildContext context) {
    final env = AppEnv.of(context);
    final route = env.streamRoute;
    final error = env.scrcpy.lastError;
    return SingleChildScrollView(
      padding: const EdgeInsets.fromLTRB(28, 20, 28, floatingNavClearance),
      child: Column(crossAxisAlignment: CrossAxisAlignment.stretch, children: [
        const _Header(),
        if (!env.scrcpy.isAvailable) ...[
          const SizedBox(height: 20),
          _WarningBanner(env.scrcpy.windows
              ? 'scrcpy not found. Run scripts\\fetch-scrcpy-windows.ps1 before building, or set CONDUIT_SCRCPY to scrcpy.exe.'
              : 'scrcpy not found (brew install scrcpy)'),
        ],
        if (route is BridgeScrcpyRoute) ...[
          const SizedBox(height: 20),
          const _RouteBanner(
              'Connected over Wi-Fi: scrcpy runs through the encrypted bridge, with Mirror, PC Mode, App Windows, Camera, audio and a full keyboard.'),
        ],
        if (route is UnavailableRoute && env.tunnel.isActive && env.tunnel.isWifiRoute) ...[
          const SizedBox(height: 20),
          _RouteBanner(env.wirelessScrcpy.needsRearm
              ? 'Your phone restarted, so Wireless scrcpy needs the cable once to re-arm (Settings → Wireless scrcpy). Until then, connect a cable to mirror.'
              : 'Connected over Wi-Fi: Screen Mirror and Phone Camera need Wireless scrcpy. Arm it in Settings (cable once) for full scrcpy over Wi-Fi.'),
        ],
        if (error != null) ...[
          const SizedBox(height: 20),
          _WarningBanner(error),
        ],
        const SizedBox(height: 20),
        LayoutBuilder(builder: (context, c) {
          if (c.maxWidth >= 860) {
            return const Row(crossAxisAlignment: CrossAxisAlignment.start, children: [
              Expanded(child: Column(children: [_ScreenMirrorCard(), SizedBox(height: 20), _PcModeCard()])),
              SizedBox(width: 20),
              Expanded(child: _PhoneCameraCard()),
            ]);
          }
          return const Column(children: [_ScreenMirrorCard(), SizedBox(height: 20), _PcModeCard(), SizedBox(height: 20), _PhoneCameraCard()]);
        }),
      ]),
    );
  }
}

class _Header extends StatelessWidget {
  const _Header();

  @override
  Widget build(BuildContext context) {
    final env = AppEnv.of(context);
    final p = context.palette;
    final ok = env.scrcpy.isAvailable;
    return Row(children: [
      Expanded(
        child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
          Text('Mirror & Camera', style: PixelType.headlineMedium.copyWith(color: p.onSurface)),
          const SizedBox(height: 4),
          Text('scrcpy display streaming, PC Mode virtual desktop & upright phone webcam', style: PixelType.bodyMedium.copyWith(color: p.onSurfaceVariant)),
        ]),
      ),
      const SizedBox(width: 12),
      Container(
        padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 6),
        decoration: ShapeDecoration(color: p.surfaceContainerHigh, shape: const StadiumBorder()),
        child: Row(mainAxisSize: MainAxisSize.min, children: [
          PixelIcon('speed', size: 15, color: ok ? p.primary : p.error),
          const SizedBox(width: 6),
          Text(ok ? 'Renderer: ${env.scrcpy.screenOptions.renderDriver.displayName}' : 'scrcpy missing',
              style: PixelType.labelSmall.copyWith(color: p.onSurface)),
        ]),
      ),
    ]);
  }
}

// Shared pieces

class _WarningBanner extends StatelessWidget {
  const _WarningBanner(this.message);
  final String message;

  @override
  Widget build(BuildContext context) {
    final p = context.palette;
    return Container(
      padding: const EdgeInsets.symmetric(horizontal: 16, vertical: 12),
      decoration: ShapeDecoration(color: p.errorContainer, shape: squircle(18)),
      child: Row(children: [
        PixelIcon('warning', size: 18, filled: true, color: p.onErrorContainer),
        const SizedBox(width: 10),
        Expanded(child: Text(message, style: PixelType.bodyMedium.copyWith(color: p.onErrorContainer))),
      ]),
    );
  }
}

class _RouteBanner extends StatelessWidget {
  const _RouteBanner(this.text);
  final String text;

  @override
  Widget build(BuildContext context) {
    final p = context.palette;
    return Container(
      padding: const EdgeInsets.all(14),
      decoration: ShapeDecoration(color: p.primaryContainer, shape: squircle(20)),
      child: Row(children: [
        PixelIcon('lock', size: 18, filled: true, color: p.onPrimaryContainer),
        const SizedBox(width: 10),
        Expanded(child: Text(text, style: PixelType.bodyMedium.copyWith(color: p.onPrimaryContainer))),
      ]),
    );
  }
}

/// PixelCard 28/22 in surfaceContainerLow.
class _MirrorCard extends StatelessWidget {
  const _MirrorCard({required this.children, this.gap = 18});
  final List<Widget> children;
  final double gap;

  @override
  Widget build(BuildContext context) {
    return PixelCard(
      radius: 28,
      padding: 22,
      color: context.palette.surfaceContainerLow,
      child: Column(crossAxisAlignment: CrossAxisAlignment.stretch, children: [
        for (var i = 0; i < children.length; i++) ...[if (i > 0) SizedBox(height: gap), children[i]],
      ]),
    );
  }
}

class _CardHeader extends StatelessWidget {
  const _CardHeader({required this.icon, required this.filled, required this.title, required this.subtitle, this.badge});
  final String icon;
  final bool filled;
  final String title;
  final String subtitle;
  final Widget? badge;

  @override
  Widget build(BuildContext context) {
    final p = context.palette;
    return Row(children: [
      Container(
        width: 44,
        height: 44,
        decoration: ShapeDecoration(color: p.surfaceContainer, shape: squircle(14)),
        child: Center(child: PixelIcon(icon, size: 22, filled: filled, color: p.primary)),
      ),
      const SizedBox(width: 12),
      Expanded(
        child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
          Text(title, maxLines: 1, overflow: TextOverflow.ellipsis, style: PixelType.titleLarge.copyWith(color: p.onSurface)),
          const SizedBox(height: 2),
          Text(subtitle, style: PixelType.labelSmall.copyWith(color: p.onSurfaceVariant)),
        ]),
      ),
      if (badge != null) ...[const SizedBox(width: 8), badge!],
    ]);
  }
}

class _GroupLabel extends StatelessWidget {
  const _GroupLabel(this.text, {this.trailing});
  final String text;
  final Widget? trailing;

  @override
  Widget build(BuildContext context) {
    final label = Text(text, style: PixelType.labelSmall.copyWith(color: context.palette.outline));
    if (trailing == null) return label;
    return Row(children: [label, const Spacer(), trailing!]);
  }
}

/// A labelled block: ALL-CAPS label, 8 px, content.
class _Section extends StatelessWidget {
  const _Section(this.label, this.child);
  final String label;
  final Widget child;

  @override
  Widget build(BuildContext context) => Column(crossAxisAlignment: CrossAxisAlignment.stretch, children: [
        _GroupLabel(label),
        const SizedBox(height: 8),
        child,
      ]);
}

/// A horizontally scrolling chip row (the Mac's `ScrollView(.horizontal)`), so narrow columns
/// never overflow.
class _ChipRow extends StatelessWidget {
  const _ChipRow(this.chips);
  final List<Widget> chips;

  @override
  Widget build(BuildContext context) => SingleChildScrollView(
        scrollDirection: Axis.horizontal,
        clipBehavior: Clip.none,
        child: Row(children: [
          for (var i = 0; i < chips.length; i++) ...[if (i > 0) const SizedBox(width: 8), chips[i]],
        ]),
      );
}

/// Disabled block: no input, optionally dimmed to 0.45.
class _Locked extends StatelessWidget {
  const _Locked({required this.locked, required this.child, this.dim = true});
  final bool locked;
  final bool dim;
  final Widget child;

  @override
  Widget build(BuildContext context) =>
      IgnorePointer(ignoring: locked, child: Opacity(opacity: locked && dim ? 0.45 : 1, child: child));
}

class _SwitchRow extends StatelessWidget {
  const _SwitchRow({required this.title, required this.subtitle, required this.position, required this.value, required this.onChanged});
  final String title;
  final String subtitle;
  final SegmentPosition position;
  final bool value;
  final ValueChanged<bool> onChanged;

  @override
  Widget build(BuildContext context) {
    final p = context.palette;
    return PixelGroupRow(
      position: position,
      baseColor: p.surfaceContainer,
      padding: const EdgeInsets.fromLTRB(14, 12, 14, 12),
      child: Row(children: [
        Expanded(
          child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
            Text(title, style: PixelType.labelLarge.copyWith(color: p.onSurface)),
            const SizedBox(height: 2),
            Text(subtitle, style: PixelType.labelSmall.copyWith(color: p.onSurfaceVariant)),
          ]),
        ),
        const SizedBox(width: 12),
        PixelSwitch(value: value, onChanged: onChanged),
      ]),
    );
  }
}

/// Slider box: padding 14, surfaceContainer, corner 18.
class _SliderBox extends StatelessWidget {
  const _SliderBox({required this.title, required this.value, required this.slider, required this.scale, this.trailing});
  final String title;
  final String value;
  final Widget slider;
  final List<String> scale;
  final Widget? trailing;

  @override
  Widget build(BuildContext context) {
    final p = context.palette;
    final scaleStyle = PixelType.numeric(11, weight: 400).copyWith(color: p.onSurfaceVariant);
    return Container(
      padding: const EdgeInsets.all(14),
      decoration: ShapeDecoration(color: p.surfaceContainer, shape: squircle(18)),
      child: Column(crossAxisAlignment: CrossAxisAlignment.stretch, children: [
        SizedBox(
          height: 26,
          child: Row(children: [
            Text(title, style: PixelType.labelMedium.copyWith(color: p.onSurface)),
            const Spacer(),
            Text(value, style: PixelType.numeric(13, weight: 600).copyWith(color: p.primary)),
            if (trailing != null) ...[const SizedBox(width: 8), trailing!],
          ]),
        ),
        const SizedBox(height: 8),
        slider,
        const SizedBox(height: 8),
        Row(mainAxisAlignment: MainAxisAlignment.spaceBetween, children: [for (final s in scale) Text(s, style: scaleStyle)]),
      ]),
    );
  }
}

Widget _liveBadge() => const PixelStatusChip('Live', tone: ChipTone.positive, padding: EdgeInsets.symmetric(horizontal: 10, vertical: 5));

// Screen Mirror

class _ScreenMirrorCard extends StatelessWidget {
  const _ScreenMirrorCard();

  @override
  Widget build(BuildContext context) {
    final env = AppEnv.of(context);
    final p = context.palette;
    final m = env.scrcpy;
    final o = m.screenOptions;
    final running = env.isMirroring;
    final route = env.streamRoute;
    void set(ScrcpyScreenOptions next) => m.screenOptions = next;
    final mbps = (o.bitRate ?? 8000000) / 1000000;
    return _MirrorCard(children: [
      _CardHeader(
        icon: 'screen_share',
        filled: running,
        title: 'Screen Mirror',
        subtitle: '${route is BridgeScrcpyRoute ? 'Encrypted Wi-Fi scrcpy' : 'USB scrcpy'} · pinned ${o.renderDriver.displayName} renderer',
        badge: running ? _liveBadge() : null,
      ),
      _Section(
        'STREAMING PRESET',
        PixelSegmentedButtons<ScrcpyQualityPreset>(
          options: const [ScrcpyQualityPreset.balanced, ScrcpyQualityPreset.sharp, ScrcpyQualityPreset.lowLatency],
          selected: m.selectedPreset ?? ScrcpyQualityPreset.balanced,
          trackColor: p.surfaceContainer,
          label: (v) => switch (v) {
            ScrcpyQualityPreset.balanced => 'Balanced',
            ScrcpyQualityPreset.sharp => 'Sharp',
            ScrcpyQualityPreset.lowLatency => 'Low Latency',
            ScrcpyQualityPreset.wifi => 'Wi-Fi',
          },
          onSelect: (v) {
            m.selectedPreset = v;
            set(o.applying(v));
          },
        ),
      ),
      _SliderBox(
        title: 'Bit Rate',
        value: '${mbps.round()} Mbps',
        slider: PixelSlider(value: mbps.toDouble(), min: 4, max: 24, step: 4, stops: 6, onChanged: (v) => set(o.copyWith(bitRate: v.round() * 1000000))),
        scale: const ['4 Mbps', '16 Mbps', '24 Mbps'],
      ),
      Column(crossAxisAlignment: CrossAxisAlignment.stretch, children: [
        const _GroupLabel('MAX SIZE'),
        const SizedBox(height: 10),
        _ChipRow([
          for (final (v, t) in const [(null, 'Native'), (1920, '1920 px'), (1280, '1280 px'), (1024, '1024 px'), (800, '800 px')])
            PixelFilterChip(t, selected: o.maxSize == v, onTap: () => set(o.copyWith(maxSize: v))),
        ]),
        const SizedBox(height: 10),
        const _GroupLabel('MAX FPS & CODEC'),
        const SizedBox(height: 10),
        _ChipRow([
          for (final (v, t) in const [(null, 'Auto FPS'), (30, '30 fps'), (60, '60 fps'), (90, '90 fps'), (120, '120 fps')])
            PixelFilterChip(t, selected: o.maxFps == v, onTap: () => set(o.copyWith(maxFps: v))),
          PixelFilterChip('H.264', selected: o.codec == ScrcpyVideoCodec.h264, onTap: () => set(o.copyWith(codec: ScrcpyVideoCodec.h264))),
          PixelFilterChip('H.265', selected: o.codec == ScrcpyVideoCodec.h265, onTap: () => set(o.copyWith(codec: ScrcpyVideoCodec.h265))),
        ]),
        const SizedBox(height: 10),
        const _GroupLabel('ROTATION LOCK'),
        const SizedBox(height: 10),
        _ChipRow([
          for (final (v, t) in const <(ScrcpyRotationLock, String)>[
            (ScrcpyRotationLock.unlocked, 'Unlocked'),
            (ScrcpyRotationLock.initial, 'Initial'),
            (RotationLocked(0), '0°'),
            (RotationLocked(90), '90°'),
            (RotationLocked(180), '180°'),
            (RotationLocked(270), '270°'),
          ])
            PixelFilterChip(t, selected: o.rotationLock == v, onTap: () => set(o.copyWith(rotationLock: v))),
        ]),
      ]),
      PixelSegmentedGroup(children: [
        _SwitchRow(title: 'Audio Passthrough', subtitle: 'Stream phone audio to PC', position: SegmentPosition.first, value: o.audioEnabled, onChanged: (v) => set(o.copyWith(audioEnabled: v))),
        _SwitchRow(title: 'Stay Awake', subtitle: 'Keep device awake while plugged in', position: SegmentPosition.middle, value: o.stayAwake, onChanged: (v) => set(o.copyWith(stayAwake: v))),
        _SwitchRow(title: 'Turn Screen Off', subtitle: 'Conserve battery on phone display', position: SegmentPosition.middle, value: o.screenOff, onChanged: (v) => set(o.copyWith(screenOff: v))),
        _SwitchRow(title: 'Always on Top', subtitle: 'Float mirror window above other apps', position: SegmentPosition.middle, value: o.alwaysOnTop, onChanged: (v) => set(o.copyWith(alwaysOnTop: v))),
        _SwitchRow(title: 'Borderless Window', subtitle: 'Hide window title bar chrome', position: SegmentPosition.middle, value: o.borderless, onChanged: (v) => set(o.copyWith(borderless: v))),
        _SwitchRow(title: 'Flex Display', subtitle: 'Resizable virtual display mirror', position: SegmentPosition.last, value: o.flexDisplay, onChanged: (v) => set(o.copyWith(flexDisplay: v))),
      ]),
      PixelPillButton(
        running ? 'Stop Mirror' : 'Start Mirror',
        icon: running ? 'close' : 'play_arrow',
        role: running ? PillRole.destructive : PillRole.primary,
        height: 44,
        fillWidth: true,
        enabled: running || route.isScrcpy,
        onPressed: () {
          env.scrcpy.clearError();
          env.toggleMirror();
        },
      ),
    ]);
  }
}

// PC Mode (settings, status and Start / Stop; the session is lib/pcmode/pc_mode_controller.dart)

class _PcModeCard extends StatefulWidget {
  const _PcModeCard();

  @override
  State<_PcModeCard> createState() => _PcModeCardState();
}

class _PcModeCardState extends State<_PcModeCard> {
  static const _presets = <(String, int, int, int)>[
    ('1920 × 1080 · 160 dpi', 1920, 1080, 160),
    ('1920 × 1080 · 240 dpi', 1920, 1080, 240),
    ('2560 × 1440 · 280 dpi', 2560, 1440, 280),
    ('2560 × 1440 · 200 dpi', 2560, 1440, 200),
    ('1280 × 720 · 160 dpi', 1280, 720, 160),
  ];

  List<Display> _displays = const [];
  Display? _primary;

  @override
  void initState() {
    super.initState();
    _loadDisplays();
  }

  Future<void> _loadDisplays() async {
    try {
      final primary = await screenRetriever.getPrimaryDisplay();
      final all = await screenRetriever.getAllDisplays();
      if (mounted) {
        setState(() {
          _primary = primary;
          _displays = all;
        });
      }
    } catch (_) {
      // Match Screen shows without a size.
    }
  }

  @override
  Widget build(BuildContext context) {
    final env = AppEnv.of(context);
    final s = PcModeSettings.fromJson(env.settings.value<Object?>(PcModeSettings.settingsKey, null));
    void save(PcModeSettings next) => env.settings.setValue(PcModeSettings.settingsKey, next.toJson());
    final screen = _displays.where((d) => d.id == s.screenId).firstOrNull ?? _primary;
    final visible = screen?.visibleSize ?? screen?.size;
    final plan = screen == null || visible == null
        ? null
        : PcModeSettings.matchScreenPlan(
            visibleWidth: visible.width, visibleHeight: visible.height, scale: (screen.scaleFactor ?? 1).toDouble(), density: s.density, style: s.style);
    final matchLabel = plan == null ? 'Match Screen' : 'Match Screen · ${plan.width} × ${plan.height} · ${plan.dpi} dpi';
    Widget chips(List<Widget> c) => Wrap(spacing: 8, runSpacing: 8, children: c);
    final pc = env.pc.pcMode;
    final running = pc.isActive;
    final stopping = pc.phase == PcModePhase.stopping;
    final labels = {for (final a in env.appCatalog.apps) a.package: a.label};
    return _MirrorCard(gap: 16, children: [
      _CardHeader(
        icon: 'desktop_windows',
        filled: running,
        title: 'PC Mode (Virtual Display)',
        subtitle: pc.statusLine ?? 'Desktop-sized virtual display with freeform app windows',
        badge: pc.display != null ? _liveBadge() : null,
      ),
      if (pc.lastError != null) _WarningBanner(pc.lastError!),
      if (pc.windows.isNotEmpty)
        _Section(
          'OPEN WINDOWS',
          chips([
            for (final w in pc.windows) PixelFilterChip(labels[w.package] ?? PcModeTaskbarController.fallbackLabel(w.package), selected: w.isVisible, onTap: () {}),
          ]),
        ),
      _Section(
        'DISPLAY RESOLUTION',
        chips([
          PixelFilterChip(matchLabel, selected: s.resolution.isMatchScreen, onTap: () => save(s.copyWith(resolution: const PcModeResolution.matchScreen()))),
          for (final (label, w, h, dpi) in _presets)
            PixelFilterChip(label, selected: s.resolution == PcModeResolution.fixed(w, h, dpi), onTap: () => save(s.copyWith(resolution: PcModeResolution.fixed(w, h, dpi)))),
        ]),
      ),
      if (s.resolution.isMatchScreen)
        _Section(
          'DENSITY',
          chips([
            for (final (v, t) in const [(DesktopDensity.compact, 'Compact'), (DesktopDensity.standard, 'Default'), (DesktopDensity.large, 'Large')])
              PixelFilterChip(t, selected: s.density == v, onTap: () => save(s.copyWith(density: v))),
          ]),
        ),
      _Section(
        'WINDOW',
        chips([
          for (final (v, t) in const [(DesktopWindowStyle.fullScreen, 'Full Screen'), (DesktopWindowStyle.windowed, 'Windowed')])
            PixelFilterChip(t, selected: s.style == v, onTap: () => save(s.copyWith(style: v))),
        ]),
      ),
      if (_displays.length > 1)
        _Section(
          'SCREEN',
          chips([
            PixelFilterChip('Main Screen', selected: s.screenId == null, onTap: () => save(s.copyWith(clearScreen: true))),
            for (final d in _displays)
              PixelFilterChip(d.name ?? 'Screen ${d.id}', selected: s.screenId == d.id, onTap: () => save(s.copyWith(screenId: d.id))),
          ]),
        ),
      PixelSegmentedGroup(children: [
        _SwitchRow(
          title: 'PC Mode Audio',
          subtitle: 'Forward audio from virtual display',
          position: SegmentPosition.single,
          value: s.audioEnabled,
          onChanged: (v) => save(s.copyWith(audioEnabled: v)),
        ),
      ]),
      if (running) Text('Resolution and window changes apply the next time PC Mode starts.', style: PixelType.labelSmall.copyWith(color: context.palette.onSurfaceVariant)),
      PixelPillButton(
        stopping ? 'Stopping…' : (running ? 'Stop PC Mode' : 'Start PC Mode'),
        icon: running ? 'close' : 'open_in_new',
        role: running ? PillRole.destructive : PillRole.primary,
        height: 44,
        fillWidth: true,
        enabled: !stopping && (running || env.streamRoute.isScrcpy),
        tooltip: 'PC Mode creates a virtual display through adb: USB, or Wireless scrcpy over encrypted Wi-Fi',
        onPressed: env.pc.togglePcMode,
      ),
    ]);
  }
}

// Phone Camera

class _PhoneCameraCard extends StatelessWidget {
  const _PhoneCameraCard();

  @override
  Widget build(BuildContext context) {
    final env = AppEnv.of(context);
    final p = context.palette;
    final cam = env.camera;
    final rec = env.cameraRecording;
    final running = env.isCameraRunning;
    final route = env.streamRoute;
    // Changing these relaunches scrcpy, which would end the file.
    final locked = rec.isActive || cam.isRecordingLocked;
    final front = cam.facing == ScrcpyCameraFacing.front;
    final orientationTag = cam.orientationMode.manual ?? 'auto';
    final aspectTag = switch (cam.aspectRatio) {
      null => 'default',
      CameraAspectSensor() => 'sensor',
      CameraAspectRatio(:final width, :final height) => '$width:$height',
    };
    Widget? badge;
    if (rec.isRecording) {
      badge = const PixelStatusChip('Recording', icon: 'fiber_manual_record', tone: ChipTone.error, padding: EdgeInsets.symmetric(horizontal: 10, vertical: 5));
    } else if (running) {
      badge = const PixelStatusChip('Streaming', icon: 'videocam', tone: ChipTone.positive, padding: EdgeInsets.symmetric(horizontal: 10, vertical: 5));
    }
    return _MirrorCard(children: [
      _CardHeader(
        icon: 'photo_camera',
        filled: running,
        title: 'Phone Camera',
        subtitle: '${route is BridgeScrcpyRoute ? 'Encrypted Wi-Fi scrcpy' : 'USB scrcpy'} · upright preview with auto gravity tracking',
        badge: badge,
      ),
      _Locked(
        locked: locked,
        child: _Section(
          'CAMERA LENS',
          PixelSegmentedButtons<ScrcpyCameraFacing>(
            options: ScrcpyCameraFacing.values,
            selected: cam.facing,
            trackColor: p.surfaceContainer,
            label: (f) => f == ScrcpyCameraFacing.back ? 'Back Camera' : 'Front Camera',
            onSelect: cam.setFacing,
          ),
        ),
      ),
      _Locked(
        locked: locked,
        dim: false,
        child: Column(crossAxisAlignment: CrossAxisAlignment.stretch, children: [
          _GroupLabel(
            'ORIENTATION',
            trailing: cam.orientationMode.isAuto ? Text('Physical: ${cam.physicalDeg}°', style: PixelType.numeric(11, weight: 600).copyWith(color: p.primary)) : null,
          ),
          const SizedBox(height: 8),
          _ChipRow([
            for (final (v, t) in const [('auto', 'Auto'), ('0', '0°'), ('90', '90°'), ('180', '180°'), ('270', '270°')])
              PixelFilterChip(t,
                  selected: orientationTag == v,
                  onTap: () => cam.setOrientationMode(v == 'auto' ? const CameraOrientationMode.auto() : CameraOrientationMode.manual(v))),
          ]),
          const SizedBox(height: 8),
          Text('Auto tracks phone rotation; pick a fixed angle to lock.', style: PixelType.labelSmall.copyWith(color: p.onSurfaceVariant)),
        ]),
      ),
      _Locked(
        locked: locked,
        dim: false,
        child: _Section(
          'ASPECT RATIO',
          _ChipRow([
            for (final (v, t) in const [('default', 'Default'), ('sensor', 'Sensor'), ('4:3', '4:3'), ('16:9', '16:9')])
              PixelFilterChip(t, selected: aspectTag == v, onTap: () {
                cam.aspectRatio = switch (v) {
                  'sensor' => ScrcpyCameraAspectRatio.sensor,
                  '4:3' => ScrcpyCameraAspectRatio.fourByThree,
                  '16:9' => ScrcpyCameraAspectRatio.sixteenByNine,
                  _ => null,
                };
              }),
          ]),
        ),
      ),
      _Locked(
        locked: locked,
        dim: false,
        child: _SliderBox(
          title: 'Zoom',
          value: '${(cam.zoom ?? 1.0).toStringAsFixed(2)}x',
          trailing: cam.zoom != null ? PixelPillButton('Reset', role: PillRole.surface, height: 26, onPressed: () => cam.zoom = null) : null,
          slider: PixelSlider(value: cam.zoom ?? 1.0, min: 1, max: 5, step: 0.25, stops: 5, onChanged: (v) => cam.zoom = v <= 1.0 ? null : v),
          scale: const ['1.0x', '3.0x', '5.0x'],
        ),
      ),
      PixelQuickTile(
        title: 'Torch (Flashlight)',
        subtitle: front ? 'Available on back camera only' : (cam.torch ? 'LED flashlight active' : 'Tap to toggle flash'),
        icon: cam.torch && !front ? 'flashlight_on' : 'flashlight_off',
        active: cam.torch && !front,
        enabled: !front && !locked,
        onTap: () => cam.torch = !cam.torch,
      ),
      CameraRecordingPanel(recorder: rec, routeAllowsRecording: env.canRecordCamera),
      if (cam.statusLine.isNotEmpty) Text(cam.statusLine, style: PixelType.bodyMedium.copyWith(color: p.onSurfaceVariant)),
      PixelPillButton(
        running ? (rec.isActive ? 'Stop Recording & Camera' : 'Stop Camera Preview') : 'Start Camera Preview',
        icon: running ? 'close' : 'videocam',
        role: running ? PillRole.destructive : PillRole.primary,
        height: 44,
        fillWidth: true,
        enabled: running || route.isScrcpy,
        onPressed: () {
          env.scrcpy.clearError();
          env.toggleCamera();
        },
      ),
    ]);
  }
}
