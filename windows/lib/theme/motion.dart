// Port of PixelMotion.swift / MotionMath.swift: six spring tokens (mass 1, damping 2ζ√k), used as
// Flutter curves over their settle time. Reduce Motion makes spatial springs critically damped.

import 'dart:math' as math;

import 'package:flutter/animation.dart';
import 'package:flutter/physics.dart';

class PixelSpring {
  const PixelSpring(this.stiffness, this.dampingRatio);

  final double stiffness;
  final double dampingRatio;

  double get damping => 2 * dampingRatio * math.sqrt(stiffness);

  /// Settle time: ln(1000) / decay, decay = ζω (ζ < 1) or ω (ζ >= 1).
  Duration get duration {
    final omega = math.sqrt(stiffness);
    final decay = dampingRatio < 1 ? dampingRatio * omega : omega;
    return Duration(microseconds: (math.log(1000) / decay * 1e6).round());
  }

  Curve get curve => _SpringCurve(this);

  PixelSpring critical() => PixelSpring(stiffness, 1.0);
}

class _SpringCurve extends Curve {
  _SpringCurve(PixelSpring spring)
      : _sim = SpringSimulation(
          SpringDescription(mass: 1, stiffness: spring.stiffness, damping: spring.damping),
          0,
          1,
          0,
        ),
        _seconds = spring.duration.inMicroseconds / 1e6;

  final SpringSimulation _sim;
  final double _seconds;

  @override
  double transformInternal(double t) => _sim.x(t * _seconds);
}

abstract final class PixelMotion {
  /// Set from the platform's reduce-motion / animations-off setting.
  static bool reduceMotion = false;

  static const _fastSpatial = PixelSpring(800, 0.6);
  static const _defaultSpatial = PixelSpring(380, 0.8);
  static const _slowSpatial = PixelSpring(200, 0.8);
  static const fastEffects = PixelSpring(3800, 1.0);
  static const defaultEffects = PixelSpring(1600, 1.0);
  static const slowEffects = PixelSpring(800, 1.0);

  static PixelSpring get fastSpatial => reduceMotion ? _fastSpatial.critical() : _fastSpatial;
  static PixelSpring get defaultSpatial => reduceMotion ? _defaultSpatial.critical() : _defaultSpatial;
  static PixelSpring get slowSpatial => reduceMotion ? _slowSpatial.critical() : _slowSpatial;

  /// Press feedback scale (none under Reduce Motion).
  static double pressScale(double scale) => reduceMotion ? 1 : scale;
}
