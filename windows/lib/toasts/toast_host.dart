// The toast-host process (`conduit_windows --toast-host`): a frameless, always-on-top,
// non-activating window at the top-right that shows up to four Pixel toast cards.
// Port of FloatingToastController.swift (docs/mac-design-spec.md "Floating toasts").

import 'dart:async';
import 'dart:convert';
import 'dart:io';
import 'dart:typed_data';

import 'package:flutter/widgets.dart';
import 'package:material_ui/material_ui.dart' show MaterialApp, TextField, InputDecoration, InputBorder, Material, MaterialType;
import 'package:screen_retriever/screen_retriever.dart';
import 'package:window_manager/window_manager.dart';

import '../src/rust/api/window.dart' as rw;
import '../src/rust/frb_generated.dart';
import '../theme/motion.dart';
import '../theme/palette.dart';
import '../theme/pixel_icon.dart';
import '../theme/pixel_theme.dart';
import '../theme/typography.dart';
import 'toast_protocol.dart';
import '../app/frames.dart';

const double toastWidth = 368;
const double toastMargin = 14;
const double toastSpacing = 10;
const int maxToasts = 4;

Future<void> runToastHost() async {
  WidgetsFlutterBinding.ensureInitialized();
  await RustLib.init();
  await windowManager.ensureInitialized();
  await windowManager.waitUntilReadyToShow(
    const WindowOptions(
      size: Size(toastWidth, 120),
      titleBarStyle: TitleBarStyle.hidden,
      skipTaskbar: true,
      alwaysOnTop: true,
      backgroundColor: Color(0x00000000),
      windowButtonVisibility: false,
    ),
    () async {
      await windowManager.setAsFrameless();
      // Linux: the runner makes helper windows undecorated (no shadow); the plugin has no setHasShadow.
      if (!Platform.isLinux) await windowManager.setHasShadow(false);
      await windowManager.setResizable(false);
    },
  );
  runApp(const _ToastHostApp());
}

class _ToastHostApp extends StatefulWidget {
  const _ToastHostApp();

  @override
  State<_ToastHostApp> createState() => _ToastHostAppState();
}

class _Entry {
  _Entry(this.item);
  ToastItem item;
  String? status;
  bool replying = false;
  bool hovered = false;
  bool busy = false;
  Timer? timer;
  final GlobalKey key = GlobalKey();
}

/// A handoff panel (screenshot preview / share from phone): HandoffToastPanel + ScreenshotPreviewPanel.
class _Panel {
  _Panel(this.id, this.spec);
  final String id;
  Map<String, dynamic> spec;
  String? status;
  bool hovered = false;
  Timer? timer;
  Uint8List? image;
}

class _ToastHostAppState extends State<_ToastHostApp> {
  final List<_Panel> _panels = [];
  PixelPalette _palette = PixelPalette.pixelBlueDark;
  final List<_Entry> _entries = [];
  final _column = GlobalKey();
  Timer? _idle;
  bool _visible = false;
  bool _styled = false;
  double _lastHeight = 0;

  @override
  void initState() {
    super.initState();
    stdin.transform(utf8.decoder).transform(const LineSplitter()).listen(_onLine, onDone: () => exit(0));
  }

  void _send(Map<String, dynamic> m) => stdout.write(encodeLine(m));

  void _onLine(String line) {
    final Map<String, dynamic> m;
    try {
      m = jsonDecode(line) as Map<String, dynamic>;
    } catch (_) {
      return;
    }
    switch (m['type']) {
      case 'palette':
        setState(() => _palette = paletteFromJson(m['palette'] as Map<String, dynamic>));
      case 'show':
        _show(ToastItem.fromJson(m['item'] as Map<String, dynamic>));
      case 'dismiss':
        _remove(m['key'] as String);
      case 'dismissAll':
        for (final e in [..._entries]) {
          _remove(e.item.key);
        }
      case 'panel':
        _showPanel(m['id'] as String, (m['spec'] as Map).cast<String, dynamic>());
      case 'panelUpdate':
        final pn = _findPanel(m['id'] as String);
        if (pn != null) {
          setState(() {
            pn.spec = {...pn.spec, ...(m['spec'] as Map).cast<String, dynamic>()};
            if (m.containsKey('status')) pn.status = m['status'] as String?;
          });
          _armPanel(pn, m['timeoutMs'] as int?);
          _layoutWindow();
        }
      case 'panelClose':
        _closePanel(m['id'] as String);
      case 'status':
        final e = _find(m['key'] as String);
        if (e != null) {
          setState(() {
            e.status = m['text'] as String?;
            e.busy = false;
            if (m['replied'] == true) e.replying = false;
          });
          final closeAfter = m['closeAfterMs'] as int?;
          _arm(e, closeAfter ?? (m['error'] == true ? 5000 : null));
        }
    }
  }

  _Panel? _findPanel(String id) {
    for (final pn in _panels) {
      if (pn.id == id) return pn;
    }
    return null;
  }

  void _showPanel(String id, Map<String, dynamic> spec) {
    _idle?.cancel();
    var pn = _findPanel(id);
    setState(() {
      if (pn == null) {
        pn = _Panel(id, spec);
        _panels.insert(0, pn!);
      } else {
        pn!.spec = spec;
      }
      final b64 = spec['imageB64'] as String?;
      pn!.image = b64 == null ? null : base64Decode(b64);
      pn!.status = spec['status'] as String?;
    });
    _armPanel(pn!, spec['timeoutMs'] as int?);
    _layoutWindow();
  }

  void _armPanel(_Panel pn, [int? ms]) {
    pn.timer?.cancel();
    if (pn.hovered || pn.spec['busy'] == true) return;
    final d = ms ?? (pn.spec['timeoutMs'] as int? ?? 8000);
    if (d <= 0) return;
    pn.timer = Timer(Duration(milliseconds: d), () => _closePanel(pn.id, notify: true));
  }

  void _closePanel(String id, {bool notify = false}) {
    final pn = _findPanel(id);
    if (pn == null) return;
    pn.timer?.cancel();
    setState(() => _panels.remove(pn));
    if (notify) _send({'type': 'panelClosed', 'id': id});
    _layoutWindow();
  }

  _Entry? _find(String key) {
    for (final e in _entries) {
      if (e.item.key == key) return e;
    }
    return null;
  }

  void _show(ToastItem item) {
    _idle?.cancel();
    final existing = _find(item.key);
    setState(() {
      if (existing != null) {
        existing.item = item; // same key updates in place
      } else {
        _entries.insert(0, _Entry(item)); // newest on top
        while (_entries.length > maxToasts) {
          _entries.removeLast().timer?.cancel();
        }
      }
    });
    _arm(existing ?? _entries.first);
    _layoutWindow();
  }

  /// 6 s (15 s with a one-time code); paused while hovered, replying or busy.
  void _arm(_Entry e, [int? ms]) {
    e.timer?.cancel();
    if (e.hovered || e.replying || e.busy) return;
    final d = Duration(milliseconds: ms ?? (e.item.otp != null ? 15000 : 6000));
    e.timer = Timer(d, () => _remove(e.item.key));
  }

  void _remove(String key) {
    final e = _find(key);
    if (e == null) return;
    e.timer?.cancel();
    setState(() => _entries.remove(e));
    _layoutWindow();
  }

  Future<void> _layoutWindow() async {
    await laidOutFrame(windowVisible: _visible);
    if (!mounted) return;
    if (_entries.isEmpty && _panels.isEmpty) {
      if (_visible) {
        _visible = false;
        await windowManager.hide();
      }
      _idle?.cancel();
      _idle = Timer(const Duration(seconds: 60), () => exit(0));
      return;
    }
    final box = _column.currentContext?.findRenderObject() as RenderBox?;
    final h = (box?.size.height ?? 120).ceilToDouble();
    final display = await screenRetriever.getPrimaryDisplay();
    final origin = display.visiblePosition ?? Offset.zero;
    final area = display.visibleSize ?? display.size;
    if (h != _lastHeight || !_visible) {
      _lastHeight = h;
      await windowManager.setBounds(Rect.fromLTWH(origin.dx + area.width - toastWidth - toastMargin, origin.dy + toastMargin, toastWidth, h));
    }
    if (!_visible) {
      _visible = true;
      await windowManager.show(inactive: true);
      if (!_styled) {
        _styled = true;
        rw.makeToastWindowNonActivating();
      }
    }
  }

  @override
  Widget build(BuildContext context) {
    return MaterialApp(
      debugShowCheckedModeBanner: false,
      color: const Color(0x00000000),
      builder: (context, _) => PixelTheme(
        palette: _palette,
        child: Material(
          type: MaterialType.transparency,
          child: Align(
            alignment: Alignment.topCenter,
            child: SingleChildScrollView(
              physics: const NeverScrollableScrollPhysics(),
              child: Column(key: _column, mainAxisSize: MainAxisSize.min, crossAxisAlignment: CrossAxisAlignment.end, children: [
                for (final pn in _panels) ...[
                  _PanelCard(
                    panel: pn,
                    onHover: (h) {
                      pn.hovered = h;
                      if (h) {
                        pn.timer?.cancel();
                      } else {
                        _armPanel(pn, 3000);
                      }
                    },
                    onButton: (b) {
                      if (b == 'close') {
                        _closePanel(pn.id, notify: true);
                        return;
                      }
                      _send({'type': 'panelAction', 'id': pn.id, 'button': b});
                    },
                  ),
                  const SizedBox(height: toastSpacing),
                ],
                for (var i = 0; i < _entries.length; i++) ...[
                  if (i > 0) const SizedBox(height: toastSpacing),
                  _ToastCard(
                    key: _entries[i].key,
                    entry: _entries[i],
                    onHover: (h) {
                      final e = _entries[i];
                      e.hovered = h;
                      if (h) {
                        e.timer?.cancel();
                      } else {
                        _arm(e, 3000);
                      }
                    },
                    onAction: (action, {int? index, String? text}) {
                      final e = _entries[i];
                      if (action == 'close') {
                        _remove(e.item.key);
                        return;
                      }
                      if (action == 'replyToggle') {
                        setState(() => e.replying = !e.replying);
                        e.replying ? e.timer?.cancel() : _arm(e);
                        _layoutWindow();
                        return;
                      }
                      setState(() {
                        e.busy = true;
                        e.status = action == 'reply' ? 'Sending…' : null;
                      });
                      _send({'type': 'action', 'key': e.item.key, 'action': action, 'index': index, 'text': text, 'package': e.item.package, 'otp': e.item.otp});
                    },
                  ),
                ],
              ]),
            ),
          ),
        ),
      ),
    );
  }
}

class _ToastCard extends StatefulWidget {
  const _ToastCard({super.key, required this.entry, required this.onHover, required this.onAction});

  final _Entry entry;
  final ValueChanged<bool> onHover;
  final void Function(String action, {int? index, String? text}) onAction;

  @override
  State<_ToastCard> createState() => _ToastCardState();
}

class _ToastCardState extends State<_ToastCard> {
  final _reply = TextEditingController();

  @override
  void dispose() {
    _reply.clear();
    _reply.dispose();
    super.dispose();
  }

  Widget _pill(String label, {required bool primary, required VoidCallback onTap}) {
    final p = context.palette;
    return GestureDetector(
      onTap: onTap,
      child: MouseRegion(
        cursor: SystemMouseCursors.click,
        // Width = text + 24, height 28 (FloatingToastController pill buttons).
        child: Container(
          height: 28,
          padding: const EdgeInsets.symmetric(horizontal: 12),
          decoration: ShapeDecoration(color: primary ? p.primaryContainer : p.surfaceContainerLow, shape: const StadiumBorder()),
          child: Center(
            widthFactor: 1,
            child: Text(label, style: PixelType.labelMedium.copyWith(fontSize: 12, fontWeight: FontWeight.w600, color: primary ? p.onPrimaryContainer : p.onSurface)),
          ),
        ),
      ),
    );
  }

  @override
  Widget build(BuildContext context) {
    final p = context.palette;
    final e = widget.entry;
    final it = e.item;
    final otp = it.redacted ? null : it.otp;
    final hasReply = !it.redacted && it.actions.any((a) => a.hasReply);
    final custom = it.redacted ? const <({int index, String title, bool hasReply})>[] : it.actions.where((a) => !a.hasReply).take(2).toList();
    return TweenAnimationBuilder<double>(
      tween: Tween(begin: 0, end: 1),
      duration: PixelMotion.defaultSpatial.duration,
      curve: PixelMotion.defaultSpatial.curve,
      builder: (context, t, child) => Opacity(
        opacity: t.clamp(0, 1),
        child: Transform.translate(offset: Offset(0, -14 * (1 - t)), child: Transform.scale(scale: 0.95 + 0.05 * t, child: child)),
      ),
      child: MouseRegion(
        onEnter: (_) => widget.onHover(true),
        onExit: (_) => widget.onHover(false),
        child: Container(
          width: toastWidth,
          padding: const EdgeInsets.fromLTRB(18, 16, 18, 16),
          decoration: ShapeDecoration(color: p.surfaceContainerHigh.withValues(alpha: 0.97), shape: RoundedSuperellipseBorder(borderRadius: BorderRadius.circular(28))),
          child: Column(crossAxisAlignment: CrossAxisAlignment.start, mainAxisSize: MainAxisSize.min, children: [
            Row(children: [
              Container(
                width: 24,
                height: 24,
                decoration: BoxDecoration(shape: BoxShape.circle, color: p.surfaceContainerLow),
                child: Center(
                  child: PixelIcon(it.redacted ? 'lock' : (otp != null ? 'security' : 'notifications_active'),
                      size: 14, filled: true, color: otp != null ? p.primaryContainer : p.onSurfaceVariant),
                ),
              ),
              const SizedBox(width: 8),
              Expanded(
                child: Text(it.appLabel.isEmpty ? it.package : it.appLabel,
                    maxLines: 1, overflow: TextOverflow.ellipsis, style: PixelType.labelMedium.copyWith(fontSize: 12, fontWeight: FontWeight.w600, color: p.onSurfaceVariant)),
              ),
              GestureDetector(
                onTap: () => widget.onAction('close'),
                child: MouseRegion(
                  cursor: SystemMouseCursors.click,
                  child: Container(
                    width: 26,
                    height: 26,
                    decoration: BoxDecoration(shape: BoxShape.circle, color: p.surfaceContainerLow.withValues(alpha: 0.75)),
                    child: Center(child: PixelIcon('close', size: 14, color: p.onSurfaceVariant)),
                  ),
                ),
              ),
            ]),
            const SizedBox(height: 8),
            Text(it.redacted ? 'Hidden for privacy' : it.title, maxLines: 2, overflow: TextOverflow.ellipsis,
                style: PixelType.labelLarge.copyWith(color: it.redacted ? p.onSurfaceVariant : p.onSurface)),
            if (it.redacted || it.text.isNotEmpty)
              Text(it.redacted ? 'Content from this app is not shown on the PC.' : it.text,
                  maxLines: 4, overflow: TextOverflow.ellipsis, style: PixelType.bodyMedium.copyWith(fontSize: 13, color: p.onSurfaceVariant)),
            if (e.replying) ...[
              const SizedBox(height: 8),
              Container(
                height: 36,
                padding: const EdgeInsets.only(left: 12, right: 4),
                decoration: ShapeDecoration(color: p.surfaceContainerLow, shape: RoundedSuperellipseBorder(borderRadius: BorderRadius.circular(18))),
                child: Row(children: [
                  Expanded(
                    child: TextField(
                      controller: _reply,
                      autofocus: true,
                      style: PixelType.bodyMedium.copyWith(fontSize: 13, color: p.onSurface),
                      decoration: InputDecoration(isCollapsed: true, border: InputBorder.none, hintText: 'Reply…', hintStyle: PixelType.bodyMedium.copyWith(fontSize: 13, color: p.onSurfaceVariant)),
                      onSubmitted: (v) => v.trim().isEmpty ? null : widget.onAction('reply', text: v.trim()),
                    ),
                  ),
                  _pill('Send', primary: true, onTap: () {
                    final v = _reply.text.trim();
                    if (v.isNotEmpty) widget.onAction('reply', text: v);
                  }),
                ]),
              ),
            ],
            const SizedBox(height: 10),
            Wrap(spacing: 8, runSpacing: 8, children: [
              if (otp != null) _pill('Copy $otp', primary: true, onTap: () => widget.onAction('copy')),
              if (hasReply) _pill(e.replying ? 'Cancel' : 'Reply', primary: false, onTap: () => widget.onAction('replyToggle')),
              for (final a in custom)
                _pill(a.title.length > 18 ? '${a.title.substring(0, 17)}…' : a.title, primary: false, onTap: () => widget.onAction('invoke', index: a.index)),
            ]),
            const SizedBox(height: 8),
            Row(children: [
              _pill('Open on Phone', primary: false, onTap: () => widget.onAction('open')),
              const SizedBox(width: 8),
              _pill('Dismiss', primary: false, onTap: () => widget.onAction('dismiss')),
              const Spacer(),
              if (e.status != null) Flexible(child: Text(e.status!, maxLines: 1, overflow: TextOverflow.ellipsis, style: PixelType.labelSmall.copyWith(color: p.onSurfaceVariant))),
            ]),
          ]),
        ),
      ),
    );
  }
}

class _PanelCard extends StatelessWidget {
  const _PanelCard({required this.panel, required this.onHover, required this.onButton});

  final _Panel panel;
  final ValueChanged<bool> onHover;
  final ValueChanged<String> onButton;

  @override
  Widget build(BuildContext context) {
    final p = context.palette;
    final spec = panel.spec;
    final buttons = ((spec['buttons'] as List?) ?? const []).cast<Map>();
    final busy = spec['busy'] == true;
    Widget pill(Map b) {
      final primary = b['primary'] == true;
      return GestureDetector(
        onTap: busy ? null : () => onButton(b['id'] as String),
        child: MouseRegion(
          cursor: busy ? MouseCursor.defer : SystemMouseCursors.click,
          child: Opacity(
            opacity: busy ? 0.45 : 1,
            child: Container(
              height: 28,
              padding: const EdgeInsets.symmetric(horizontal: 11),
              decoration: ShapeDecoration(color: primary ? p.primaryContainer : p.surfaceContainerLow, shape: const StadiumBorder()),
              child: Center(
                widthFactor: 1,
                child: Text(b['title'] as String,
                    style: PixelType.labelMedium.copyWith(fontSize: 12, fontWeight: FontWeight.w600, color: primary ? p.onPrimaryContainer : p.onSurface)),
              ),
            ),
          ),
        ),
      );
    }

    return MouseRegion(
      onEnter: (_) => onHover(true),
      onExit: (_) => onHover(false),
      child: Container(
        width: 356,
        padding: const EdgeInsets.fromLTRB(18, 16, 18, 16),
        decoration: ShapeDecoration(color: p.surfaceContainerHigh.withValues(alpha: 0.97), shape: RoundedSuperellipseBorder(borderRadius: BorderRadius.circular(28))),
        child: Column(crossAxisAlignment: CrossAxisAlignment.start, mainAxisSize: MainAxisSize.min, children: [
          Row(children: [
            Container(
              width: 24,
              height: 24,
              decoration: BoxDecoration(shape: BoxShape.circle, color: p.primaryContainer),
              child: Center(child: PixelIcon(spec['icon'] as String? ?? 'smartphone', size: 14, filled: true, color: p.onPrimaryContainer)),
            ),
            const SizedBox(width: 8),
            Expanded(
              child: Text(spec['title'] as String? ?? '', maxLines: 1, overflow: TextOverflow.ellipsis,
                  style: PixelType.labelLarge.copyWith(fontSize: 13, color: p.onSurface)),
            ),
            GestureDetector(
              onTap: () => onButton('close'),
              child: MouseRegion(
                cursor: SystemMouseCursors.click,
                child: Container(
                  width: 26,
                  height: 26,
                  decoration: BoxDecoration(shape: BoxShape.circle, color: p.surfaceContainerLow.withValues(alpha: 0.75)),
                  child: Center(child: PixelIcon('close', size: 14, color: p.onSurfaceVariant)),
                ),
              ),
            ),
          ]),
          if (panel.image != null) ...[
            const SizedBox(height: 10),
            ClipRSuperellipse(
              borderRadius: BorderRadius.circular(18),
              child: Container(
                width: 320,
                height: 238,
                color: p.surfaceContainerLow,
                child: Image.memory(panel.image!, fit: BoxFit.contain, gaplessPlayback: true),
              ),
            ),
          ],
          if ((spec['detail'] as String? ?? '').isNotEmpty) ...[
            const SizedBox(height: 8),
            Text(spec['detail'] as String, maxLines: 3, overflow: TextOverflow.ellipsis,
                style: (spec['numericDetail'] == true ? PixelType.numeric(11) : PixelType.bodyMedium.copyWith(fontSize: 12)).copyWith(color: p.onSurfaceVariant)),
          ],
          if (busy) ...[
            const SizedBox(height: 10),
            ClipRRect(
              borderRadius: BorderRadius.circular(3),
              child: SizedBox(height: 4, child: LinearProgressIndicatorLite(color: p.primaryContainer, track: p.surfaceContainerLow)),
            ),
          ],
          if (buttons.isNotEmpty) ...[
            const SizedBox(height: 10),
            Wrap(spacing: 8, runSpacing: 8, children: [for (final b in buttons) pill(b)]),
          ],
          if (panel.status != null) ...[
            const SizedBox(height: 8),
            Text(panel.status!, style: PixelType.labelSmall.copyWith(color: p.onSurfaceVariant)),
          ],
        ]),
      ),
    );
  }
}

/// Indeterminate progress stripe (no Material dependency in the toast host).
class LinearProgressIndicatorLite extends StatefulWidget {
  const LinearProgressIndicatorLite({super.key, required this.color, required this.track});

  final Color color;
  final Color track;

  @override
  State<LinearProgressIndicatorLite> createState() => _LinearProgressIndicatorLiteState();
}

class _LinearProgressIndicatorLiteState extends State<LinearProgressIndicatorLite> with SingleTickerProviderStateMixin {
  late final AnimationController _c = AnimationController(vsync: this, duration: const Duration(milliseconds: 1200))..repeat();

  @override
  void dispose() {
    _c.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    return AnimatedBuilder(
      animation: _c,
      builder: (context, _) => LayoutBuilder(builder: (context, box) {
        final w = box.maxWidth;
        final x = (_c.value * 1.4 - 0.4) * w;
        return Stack(children: [
          Positioned.fill(child: ColoredBox(color: widget.track)),
          Positioned(left: x, top: 0, bottom: 0, width: w * 0.4, child: ColoredBox(color: widget.color)),
        ]);
      }),
    );
  }
}
