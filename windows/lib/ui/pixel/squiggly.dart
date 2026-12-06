// Port of PixelSquigglyProgress: a sine wave (amp 3.2 playing, 0 paused) at 3.4 rad/s.

import 'dart:math' as math;

import 'package:flutter/scheduler.dart';
import 'package:flutter/widgets.dart';

import '../../theme/motion.dart';
import '../../theme/pixel_theme.dart';

class PixelSquigglyProgress extends StatefulWidget {
  const PixelSquigglyProgress({super.key, required this.playing, this.progress});

  final bool playing;
  final double? progress;

  @override
  State<PixelSquigglyProgress> createState() => _SquigglyState();
}

class _SquigglyState extends State<PixelSquigglyProgress> with SingleTickerProviderStateMixin {
  late final Ticker _ticker = createTicker(_tick);
  Duration _last = Duration.zero;
  double _phase = 0;
  double _amp = 0;

  void _tick(Duration e) {
    final dt = (e - _last).inMicroseconds / 1e6;
    _last = e;
    final target = widget.playing ? 3.2 : 0.0;
    // Critically damped toward the target (slowEffects, omega = sqrt(800)).
    final w = math.sqrt(800);
    _amp = target + (_amp - target) * math.exp(-w * dt);
    _phase += 3.4 * dt;
    setState(() {});
    if (!widget.playing && (_amp - target).abs() < 0.01) {
      _ticker.stop();
      _last = Duration.zero;
    }
  }

  void _sync() {
    if (PixelMotion.reduceMotion) {
      _amp = widget.playing ? 3.2 : 0;
      return;
    }
    if (!_ticker.isActive && (widget.playing || _amp > 0.01)) {
      _last = Duration.zero;
      _ticker.start();
    }
  }

  @override
  void initState() {
    super.initState();
    _sync();
  }

  @override
  void didUpdateWidget(PixelSquigglyProgress old) {
    super.didUpdateWidget(old);
    _sync();
  }

  @override
  void dispose() {
    _ticker.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final p = context.palette;
    return SizedBox(
      height: 18,
      width: double.infinity,
      child: CustomPaint(
        painter: _SquigglePainter(
          amp: _amp,
          phase: _phase,
          progress: widget.progress,
          wave: widget.playing ? p.primaryContainer : p.outline,
          track: p.outlineVariant.withValues(alpha: 0.6),
          thumb: p.primaryContainer,
        ),
      ),
    );
  }
}

class _SquigglePainter extends CustomPainter {
  _SquigglePainter({required this.amp, required this.phase, required this.progress, required this.wave, required this.track, required this.thumb});

  final double amp, phase;
  final double? progress;
  final Color wave, track, thumb;

  @override
  void paint(Canvas canvas, Size size) {
    final mid = size.height / 2;
    final end = size.width * (progress ?? 1).clamp(0.0, 1.0);
    final stroke = Paint()
      ..strokeWidth = 3.5
      ..strokeCap = StrokeCap.round
      ..style = PaintingStyle.stroke;
    final path = Path()..moveTo(0, mid + math.sin(-phase) * amp);
    for (var x = 2.0; x <= end; x += 2) {
      path.lineTo(x, mid + math.sin(x / 26 * 2 * math.pi - phase) * amp);
    }
    canvas.drawPath(path, stroke..color = wave);
    if (progress != null && progress! < 1) {
      canvas.drawLine(Offset(end, mid), Offset(size.width, mid), stroke..color = track);
      canvas.drawCircle(Offset(end, mid), 5, Paint()..color = thumb);
    }
  }

  @override
  bool shouldRepaint(_SquigglePainter o) => o.amp != amp || o.phase != phase || o.wave != wave || o.progress != progress;
}
