// Home: Now Playing. Metadata exists only when the phone shares it. Between stream updates the position moves
// on a local one-second ticker (only while playing, so nothing runs while paused). Controls the metadata says
// are unavailable are disabled with the reason.

import 'dart:async';

import 'package:flutter/widgets.dart' hide ClipboardStatus;

import '../../bridge/conduit_api.dart';
import '../../core/conduit_env.dart';
import '../../design/look.dart';
import '../../theme/motion.dart';
import '../../theme/pixel_icon.dart';
import '../../theme/pixel_theme.dart';
import '../../theme/typography.dart';
import '../../ui/pixel/buttons.dart';
import '../../ui/pixel/squiggly.dart';
import '../../ui/pixel/tactile.dart';

/// "1:05", "1:02:09".
String mediaTime(Duration d) {
  final s = d.inSeconds.abs();
  final h = s ~/ 3600, m = (s % 3600) ~/ 60, sec = (s % 60).toString().padLeft(2, '0');
  return h > 0 ? '$h:${m.toString().padLeft(2, '0')}:$sec' : '$m:$sec';
}

class NowPlayingCard extends StatelessWidget {
  const NowPlayingCard({super.key});

  @override
  Widget build(BuildContext context) {
    final env = context.env;
    return ListenableBuilder(
      listenable: env.nowPlaying,
      builder: (context, _) => _NowPlayingView(nowPlaying: env.nowPlaying.value),
    );
  }
}

class _NowPlayingView extends StatefulWidget {
  const _NowPlayingView({required this.nowPlaying});

  final NowPlaying? nowPlaying;

  @override
  State<_NowPlayingView> createState() => _NowPlayingViewState();
}

class _NowPlayingViewState extends State<_NowPlayingView> {
  Timer? _ticker;
  int _ticks = 0;

  MediaMetadata? get _m => widget.nowPlaying?.metadata;

  @override
  void initState() {
    super.initState();
    _sync();
  }

  @override
  void didUpdateWidget(_NowPlayingView old) {
    super.didUpdateWidget(old);
    if (old.nowPlaying?.sequence != widget.nowPlaying?.sequence || old.nowPlaying != widget.nowPlaying) {
      _ticks = 0;
      _sync();
    }
  }

  void _sync() {
    final m = _m;
    final run = m != null && m.isPlaying == true && m.position != null;
    if (run && _ticker == null) {
      _ticker = Timer.periodic(const Duration(seconds: 1), (_) => setState(() => _ticks++));
    } else if (!run) {
      _ticker?.cancel();
      _ticker = null;
    }
  }

  @override
  void dispose() {
    _ticker?.cancel();
    super.dispose();
  }

  Duration? get _position {
    final m = _m;
    final pos = m?.position;
    if (m == null || pos == null) return null;
    final p = pos + Duration(seconds: m.isPlaying == true ? _ticks : 0);
    final d = m.duration;
    return d != null && p > d ? d : p;
  }

  void _act(PlayerAction a, {Duration? position, String? done}) {
    final env = context.envRead;
    env.messages.run(() => env.api.playerAction(a, position: position), done: done);
  }

  @override
  Widget build(BuildContext context) {
    final p = context.palette;
    final m = _m;
    final has = m != null;
    final playing = m?.isPlaying == true;
    final pos = _position;
    final dur = m?.duration;
    final frac = pos != null && dur != null && dur.inMilliseconds > 0 ? pos.inMilliseconds / dur.inMilliseconds : null;
    final canSeek = has && m.canSeek == true && dur != null;
    final reasons = <String>[
      if (has && m.canPrev != true && m.canNext != true) 'This app does not allow skipping tracks.' else if (has && m.canNext != true) 'This app does not allow skipping ahead.' else if (has && m.canPrev != true) 'This app does not allow going back.',
      if (has && !canSeek) 'Seeking is not available for this media.',
    ];
    final line = has ? [m.artist, m.album].whereType<String>().where((s) => s.isNotEmpty).join(' — ') : '';
    final art = m?.artwork;
    final wave = PixelSquigglyProgress(playing: playing, progress: frac);
    Widget progress = wave;
    if (canSeek) {
      void seekBy(int secs) {
        final target = (pos ?? Duration.zero) + Duration(seconds: secs);
        _act(PlayerAction.seek, position: target < Duration.zero ? Duration.zero : (target > dur ? dur : target));
      }

      progress = Semantics(
        slider: true,
        label: 'Position',
        value: pos == null ? null : '${mediaTime(pos)} of ${mediaTime(dur)}',
        increasedValue: '10 seconds later',
        decreasedValue: '10 seconds earlier',
        onIncrease: () => seekBy(10),
        onDecrease: () => seekBy(-10),
        child: LayoutBuilder(
          builder: (context, c) => GestureDetector(
            behavior: HitTestBehavior.opaque,
            onTapUp: (d) => _act(PlayerAction.seek, position: dur * (d.localPosition.dx / c.maxWidth).clamp(0.0, 1.0)),
            child: wave,
          ),
        ),
      );
    }
    return Container(
      key: const ValueKey('home.nowPlaying'),
      width: double.infinity,
      padding: const EdgeInsets.all(22),
      decoration: surfaceDecoration(context, base: p.surfaceContainerHigh, radius: 28),
      child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
        Row(children: [
          Container(
            padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 5),
            decoration: ShapeDecoration(color: p.surfaceContainerLow, shape: const StadiumBorder()),
            child: Row(mainAxisSize: MainAxisSize.min, children: [
              PixelIcon('music_note', size: 15, filled: has, color: p.primary),
              const SizedBox(width: 6),
              Text('Now Playing', style: PixelType.labelSmall.copyWith(color: p.onSurface)),
            ]),
          ),
          const Spacer(),
          if (has && m.isPlaying != null) Text(playing ? 'Playing' : 'Paused', style: PixelType.labelSmall.copyWith(color: playing ? p.primary : p.onSurfaceVariant)),
        ]),
        const SizedBox(height: 18),
        if (has)
          Row(children: [
            if (art != null && art.isNotEmpty) ...[
              ClipRSuperellipse(borderRadius: BorderRadius.circular(14), child: Image.memory(art, width: 56, height: 56, fit: BoxFit.cover, gaplessPlayback: true, excludeFromSemantics: true)),
              const SizedBox(width: 14),
            ] else ...[
              Container(
                width: 56,
                height: 56,
                decoration: ShapeDecoration(color: p.surfaceContainerLow, shape: RoundedSuperellipseBorder(borderRadius: BorderRadius.circular(14))),
                child: Center(child: PixelIcon('audiotrack', size: 24, color: p.onSurfaceVariant)),
              ),
              const SizedBox(width: 14),
            ],
            Expanded(
              child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
                Text(m.title ?? 'Unknown title', maxLines: 2, overflow: TextOverflow.ellipsis, style: PixelType.titleLarge.copyWith(color: p.onSurface)),
                if (line.isNotEmpty) Text(line, maxLines: 1, overflow: TextOverflow.ellipsis, style: PixelType.bodyMedium.copyWith(color: p.onSurfaceVariant)),
              ]),
            ),
          ])
        else ...[
          Text('Nothing playing', style: PixelType.titleLarge.copyWith(color: p.onSurface)),
          const SizedBox(height: 4),
          Text('Start playback on the phone to control it here. Media shows only when the phone shares it.', style: PixelType.bodyMedium.copyWith(color: p.onSurfaceVariant)),
        ],
        if (has) ...[
          const SizedBox(height: 18),
          progress,
          const SizedBox(height: 4),
          Row(children: [
            Text(pos == null ? '–:––' : mediaTime(pos), style: PixelType.numeric(11).copyWith(color: p.onSurfaceVariant)),
            const Spacer(),
            Text(dur == null ? '–:––' : mediaTime(dur), style: PixelType.numeric(11).copyWith(color: p.onSurfaceVariant)),
          ]),
          const SizedBox(height: 12),
          Row(mainAxisAlignment: MainAxisAlignment.center, children: [
            _SkipButton(icon: 'skip_previous', label: 'Previous track', enabled: m.canPrev == true, onTap: () => _act(PlayerAction.previous)),
            const SizedBox(width: 14),
            _PlayButton(playing: playing, onTap: () => _act(playing ? PlayerAction.pause : PlayerAction.play)),
            const SizedBox(width: 14),
            _SkipButton(icon: 'skip_next', label: 'Next track', enabled: m.canNext == true, onTap: () => _act(PlayerAction.next)),
          ]),
          if (reasons.isNotEmpty) ...[
            const SizedBox(height: 10),
            Center(child: Text(reasons.join(' '), textAlign: TextAlign.center, style: PixelType.labelSmall.copyWith(color: p.onSurfaceVariant))),
          ],
        ],
      ]),
    );
  }
}

class _SkipButton extends StatelessWidget {
  const _SkipButton({required this.icon, required this.label, required this.enabled, required this.onTap});

  final String icon;
  final String label;
  final bool enabled;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) {
    final p = context.palette;
    return Opacity(
      opacity: enabled ? 1 : 0.4,
      child: PixelIconCircle(icon, size: 42, iconSize: 20, filled: true, color: p.surfaceContainerLow, tooltip: label, onPressed: enabled ? onTap : null),
    );
  }
}

/// 56x56: a circle when paused, corner 16 while playing.
class _PlayButton extends StatelessWidget {
  const _PlayButton({required this.playing, required this.onTap});

  final bool playing;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) {
    final p = context.palette;
    final spring = PixelMotion.fastSpatial;
    return PixelTactile(
      onTap: onTap,
      semanticLabel: playing ? 'Pause' : 'Play',
      focusShape: FocusShape.rounded,
      focusRadius: playing ? 16 : 28,
      builder: (context, hovered, _) => AnimatedContainer(
        duration: spring.duration,
        curve: spring.curve,
        width: 56,
        height: 56,
        decoration: BoxDecoration(color: hovered ? p.primary : p.primaryContainer, borderRadius: BorderRadius.circular(playing ? 16 : 28)),
        child: Center(child: PixelIcon(playing ? 'pause' : 'play_arrow', size: 28, filled: true, color: hovered ? p.onPrimary : p.onPrimaryContainer)),
      ),
    );
  }
}
