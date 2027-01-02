// What the window shows while the platform starts: a loading screen, then the app, or an error screen with
// "Try again". Nothing of the app is built before the platform answered.

import 'dart:async';

import 'package:flutter/widgets.dart' hide ClipboardStatus;
import 'package:material_ui/material_ui.dart' show CircularProgressIndicator, MaterialApp, Material, MaterialType;

import 'bridge/conduit_api.dart';
import 'conduit_app.dart';
import 'core/conduit_env.dart';
import 'design/look.dart';
import 'shell/window_controls.dart';
import 'theme/pixel_theme.dart';
import 'theme/typography.dart';
import 'ui/pixel/buttons.dart';
import 'ui/pixel/surfaces.dart';

class ConduitStartup extends StatefulWidget {
  const ConduitStartup({super.key, required this.create, this.controls = const NoWindowControls()});

  final Future<ConduitApi> Function() create;
  final WindowControls controls;

  @override
  State<ConduitStartup> createState() => ConduitStartupState();
}

class ConduitStartupState extends State<ConduitStartup> {
  ConduitEnv? _env;
  ConduitFailure? _failure;
  bool _starting = false;

  @override
  void initState() {
    super.initState();
    _start();
  }

  @override
  void dispose() {
    _env?.dispose();
    super.dispose();
  }

  Future<void> _start() async {
    if (_starting) return;
    setState(() {
      _starting = true;
      _failure = null;
    });
    ConduitEnv? env;
    try {
      env = ConduitEnv(await widget.create());
      await env.start();
      if (!mounted) return env.dispose();
      setState(() => _env = env);
    } catch (e) {
      env?.dispose();
      if (!mounted) return;
      // Only our own words are shown: another error's text may name files or phone data.
      setState(() => _failure = e is ConduitFailure ? e : const ConduitFailure.internal());
    } finally {
      _starting = false;
    }
  }

  @override
  Widget build(BuildContext context) {
    final env = _env;
    if (env != null) return ConduitApp(env: env, controls: widget.controls);
    final palette = paletteFor(const AppearanceSettings(), platformBrightness: MediaQueryData.fromView(View.of(context)).platformBrightness);
    return MaterialApp(
      title: 'Conduit',
      debugShowCheckedModeBanner: false,
      home: PixelTheme(
        palette: palette,
        child: Material(
          type: MaterialType.transparency,
          child: DefaultTextStyle(
            style: PixelType.bodyMedium.copyWith(color: palette.onSurface),
            child: ColoredBox(
              color: palette.surface,
              child: Stack(children: [
                // The window has no frame of its own: it can still be moved.
                Positioned(top: 0, left: 0, right: 0, height: 44, child: GestureDetector(behavior: HitTestBehavior.opaque, onPanStart: (_) => widget.controls.startDragging())),
                Center(child: _failure == null ? const _Loading() : _Failed(failure: _failure!, onRetry: _start, onQuit: widget.controls.close)),
              ]),
            ),
          ),
        ),
      ),
    );
  }
}

class _Loading extends StatelessWidget {
  const _Loading();

  @override
  Widget build(BuildContext context) {
    final p = context.palette;
    return Semantics(
      key: const Key('startup-loading'),
      liveRegion: true,
      child: Column(mainAxisSize: MainAxisSize.min, children: [
        SizedBox.square(dimension: 28, child: CircularProgressIndicator(strokeWidth: 3, color: p.primary)),
        const SizedBox(height: 16),
        Text('Starting Conduit…', style: PixelType.bodyMedium.copyWith(color: p.onSurfaceVariant)),
      ]),
    );
  }
}

class _Failed extends StatelessWidget {
  const _Failed({required this.failure, required this.onRetry, required this.onQuit});

  final ConduitFailure failure;
  final VoidCallback onRetry;
  final VoidCallback onQuit;

  @override
  Widget build(BuildContext context) {
    final p = context.palette;
    return Semantics(
      key: const Key('startup-error'),
      liveRegion: true,
      child: ConstrainedBox(
        constraints: const BoxConstraints(maxWidth: 420),
        child: Padding(
          padding: const EdgeInsets.all(24),
          child: Column(mainAxisSize: MainAxisSize.min, children: [
            PixelCircularBadge('error', size: 48, iconSize: 24, highlighted: true, iconColor: p.error),
            const SizedBox(height: 16),
            Text('Conduit could not start', style: PixelType.titleLarge.copyWith(color: p.onSurface)),
            const SizedBox(height: 8),
            Text('${failure.message} Try again. If it does not help, restart the PC or install Conduit again. Your paired phones stay saved.',
                textAlign: TextAlign.center, style: PixelType.bodyMedium.copyWith(color: p.onSurfaceVariant)),
            const SizedBox(height: 20),
            Wrap(spacing: 8, children: [
              PixelPillButton('Quit', role: PillRole.surface, onPressed: onQuit),
              PixelPillButton('Try again', icon: 'refresh', role: PillRole.primary, onPressed: onRetry),
            ]),
          ]),
        ),
      ),
    );
  }
}
