// Building blocks every page uses: the page frame, section headings, and the loading / error / offline / empty
// states, so every screen is honest about what it is waiting for.

import 'package:flutter/widgets.dart' hide ClipboardStatus;

import '../bridge/conduit_api.dart';
import '../core/conduit_env.dart';
import '../core/failure_copy.dart';
import '../design/look.dart';
import '../theme/pixel_icon.dart';
import '../theme/pixel_theme.dart';
import '../theme/typography.dart';
import '../ui/pixel/buttons.dart';
import '../ui/pixel/surfaces.dart';

/// A page: title row (with optional actions), then [children] in a scroll view. Leaves room for the pill.
class ConduitPage extends StatelessWidget {
  const ConduitPage({super.key, required this.title, this.subtitle, this.actions = const [], required this.children, this.scroll = true, this.maxWidth = 1100});

  final String title;
  final String? subtitle;
  final List<Widget> actions;
  final List<Widget> children;
  final bool scroll;
  final double maxWidth;

  @override
  Widget build(BuildContext context) {
    final p = context.palette;
    final d = context.look.density;
    final header = Padding(
      padding: EdgeInsets.fromLTRB(32 * d, 20 * d, 32 * d, 16 * d),
      child: Row(crossAxisAlignment: CrossAxisAlignment.end, children: [
        Expanded(
          child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
            Semantics(header: true, child: Text(title, style: PixelType.headlineMedium.copyWith(color: p.onSurface))),
            if (subtitle != null) ...[
              const SizedBox(height: 4),
              Text(subtitle!, style: PixelType.bodyMedium.copyWith(color: p.onSurfaceVariant)),
            ],
          ]),
        ),
        for (final a in actions) Padding(padding: const EdgeInsets.only(left: 8), child: a),
      ]),
    );
    final body = Padding(
      padding: EdgeInsets.fromLTRB(32 * d, 0, 32 * d, 120),
      child: Column(crossAxisAlignment: CrossAxisAlignment.stretch, children: [
        for (var i = 0; i < children.length; i++) ...[if (i > 0) SizedBox(height: 16 * d), children[i]],
      ]),
    );
    return Align(
      alignment: Alignment.topCenter,
      child: ConstrainedBox(
        constraints: BoxConstraints(maxWidth: maxWidth),
        child: scroll
            ? CustomScrollView(slivers: [SliverToBoxAdapter(child: header), SliverToBoxAdapter(child: body)])
            : Column(crossAxisAlignment: CrossAxisAlignment.stretch, children: [header, Expanded(child: body)]),
      ),
    );
  }
}

class SectionTitle extends StatelessWidget {
  const SectionTitle(this.text, {super.key, this.trailing});

  final String text;
  final Widget? trailing;

  @override
  Widget build(BuildContext context) => Padding(
        padding: const EdgeInsets.only(left: 4, bottom: 8, top: 4),
        child: Row(children: [
          Expanded(child: Semantics(header: true, child: Text(text, style: PixelType.titleMedium.copyWith(color: context.palette.onSurface)))),
          ?trailing,
        ]),
      );
}

class LoadingState extends StatelessWidget {
  const LoadingState({super.key, this.label = 'Loading…'});

  final String label;

  @override
  Widget build(BuildContext context) => Semantics(
        liveRegion: true,
        label: label,
        child: Padding(
          padding: const EdgeInsets.all(32),
          child: Center(child: Text(label, style: PixelType.bodyMedium.copyWith(color: context.palette.onSurfaceVariant))),
        ),
      );
}

/// A failure with its plain copy and a Retry button.
class FailureState extends StatelessWidget {
  const FailureState({super.key, required this.failure, this.onRetry});

  final ConduitFailure failure;
  final VoidCallback? onRetry;

  @override
  Widget build(BuildContext context) {
    final p = context.palette;
    final hint = failureHint(failure.code);
    return PixelCard(
      child: Row(children: [
        PixelIcon('error', size: 24, color: p.error),
        const SizedBox(width: 14),
        Expanded(
          child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
            Text(failureTitle(failure.code), style: PixelType.titleMedium.copyWith(color: p.onSurface)),
            if (hint.isNotEmpty) Text(hint, style: PixelType.bodyMedium.copyWith(color: p.onSurfaceVariant)),
          ]),
        ),
        if (onRetry != null) PixelPillButton('Retry', icon: 'refresh', onPressed: onRetry),
      ]),
    );
  }
}

/// Shown by phone-only pages while no phone is online: says why and offers the next step.
class OfflineState extends StatelessWidget {
  const OfflineState({super.key, required this.what});

  /// What the page shows once connected ("your phone's files").
  final String what;

  @override
  Widget build(BuildContext context) {
    final env = context.env;
    final paired = (env.phones.value?.phones.isNotEmpty) ?? false;
    return Column(children: [
      PixelEmptyState(
        icon: paired ? 'link_off' : 'mobile_off',
        title: paired ? 'Phone not connected' : 'No phone paired',
        message: paired ? 'Connect to see $what.' : 'Pair a phone in Settings to see $what.',
      ),
      if (paired)
        PixelPillButton('Connect', icon: 'link', role: PillRole.primary, onPressed: () => env.messages.run(env.api.connect, done: 'Connecting…')),
    ]);
  }
}
