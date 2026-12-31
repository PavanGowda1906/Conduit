// Ports of UI/PcMode/TaskbarOverviewView.swift, AppDrawerView.swift, NotificationsPopoverView.swift,
// QuickSettingsPanelView.swift and TaskbarToastView.swift. Each renders a plain host model and
// reports clicks as actions. Drafts (drawer search, notification reply) live only in widget state.

import 'package:flutter/services.dart';
import 'package:flutter/widgets.dart';
import 'package:material_ui/material_ui.dart' show CircularProgressIndicator, InputBorder, InputDecoration, Material, MaterialType, TextField;

import '../../theme/pixel_icon.dart';
import '../pc_mode_tray_core.dart';
import '../phone_system_controls.dart';
import '../phone_tasks.dart' show MediaVolume;
import 'pcmode_protocol.dart';
import 'pcmode_style.dart';
import 'taskbar_view.dart';

BoxDecoration _card({Color color = PcStyle.container, double radius = PcStyle.radiusXL, double alpha = 0.95}) => BoxDecoration(
      color: color.withValues(alpha: alpha),
      borderRadius: BorderRadius.circular(radius),
      border: Border.all(color: PcStyle.outline),
    );

ShapeDecoration _pill(Color color, {bool outlined = true}) =>
    ShapeDecoration(color: color, shape: StadiumBorder(side: outlined ? const BorderSide(color: PcStyle.outline) : BorderSide.none));

Widget _spinner([double size = 16]) =>
    SizedBox.square(dimension: size, child: const CircularProgressIndicator(strokeWidth: 2, color: PcStyle.onSurfaceVariant));

// MARK: Overview

/// The nav pill's square: the windows open on the PC Mode display, top first. Click focuses a
/// window, Alt-click or its close button closes it.
class OverviewPopover extends StatelessWidget {
  const OverviewPopover({super.key, required this.windows, required this.onAction, required this.onMenu});

  static const width = 384.0;
  static const rowHeight = 44.0;
  static const maxVisibleRows = 8;

  final List<HostWindowEntry> windows;
  final PcAction onAction;
  final PcMenuOpener onMenu;

  @override
  Widget build(BuildContext context) {
    final rows = Column(mainAxisSize: MainAxisSize.min, children: [
      for (var i = 0; i < windows.length; i++) ...[
        if (i > 0) const SizedBox(height: PcStyle.spaceXS),
        _OverviewRow(entry: windows[i], onAction: onAction, onMenu: onMenu),
      ],
    ]);
    return Container(
      width: width,
      padding: const EdgeInsets.all(PcStyle.spaceLG),
      decoration: _card(),
      child: Column(mainAxisSize: MainAxisSize.min, crossAxisAlignment: CrossAxisAlignment.start, children: [
        Row(crossAxisAlignment: CrossAxisAlignment.baseline, textBaseline: TextBaseline.alphabetic, children: [
          Text('Open Windows', style: PcStyle.titleMd),
          const SizedBox(width: PcStyle.spaceSM),
          Text('${windows.length}', style: PcStyle.monoSm.copyWith(color: PcStyle.onSurfaceVariant)),
        ]),
        const SizedBox(height: PcStyle.spaceMD),
        if (windows.isEmpty)
          Padding(
            padding: const EdgeInsets.symmetric(vertical: PcStyle.spaceSM),
            child: Text('No windows are open on the PC Mode display.', style: PcStyle.bodyMd.copyWith(color: PcStyle.onSurfaceVariant)),
          )
        else if (windows.length > maxVisibleRows)
          SizedBox(height: maxVisibleRows * (rowHeight + PcStyle.spaceXS), child: SingleChildScrollView(child: rows))
        else
          rows,
        const SizedBox(height: PcStyle.spaceMD),
        Text('Click to focus or restore · Alt-click to close · right-click for more', style: PcStyle.labelSm.copyWith(color: PcStyle.onSurfaceVariant)),
      ]),
    );
  }
}

class _OverviewRow extends StatelessWidget {
  const _OverviewRow({required this.entry, required this.onAction, required this.onMenu});
  final HostWindowEntry entry;
  final PcAction onAction;
  final PcMenuOpener onMenu;

  @override
  Widget build(BuildContext context) {
    final e = entry;
    final id = {'taskId': e.taskId};
    void menu(Offset g) => onMenu(g, [
          PcMenuItem(e.isMinimized ? 'Restore' : 'Focus', action: 'focusWindow', args: id),
          PcMenuItem('Minimize', action: 'toggleMinimize', args: id, enabled: !e.isMinimized),
          PcMenuItem(e.isMaximized ? 'Restore Size' : 'Maximize', action: 'toggleMaximize', args: id),
          null,
          PcMenuItem('Snap Left', action: 'snap', args: {...id, 'side': 'left'}),
          PcMenuItem('Snap Right', action: 'snap', args: {...id, 'side': 'right'}),
          null,
          PcMenuItem('Close', action: 'closeWindow', args: id),
        ]);
    Widget small(String icon, String tip, String action) => PcFlatButton(
          tooltip: tip,
          onPressed: () => onAction(action, id),
          child: SizedBox.square(dimension: 28, child: Center(child: PixelIcon(icon, size: 14, color: PcStyle.onSurfaceVariant))),
        );
    return Row(children: [
      Expanded(
        child: PcFlatButton(
          resting: e.isFocused ? PcStyle.containerHigh : const Color(0x00000000),
          radius: PcStyle.radiusMD,
          tooltip: e.isFocused ? '${e.label} (focused)' : 'Focus ${e.label}',
          onPressed: () => onAction(HardwareKeyboard.instance.isAltPressed ? 'closeWindow' : 'focusWindow', id),
          onSecondary: menu,
          child: Container(
            height: OverviewPopover.rowHeight,
            padding: const EdgeInsets.symmetric(horizontal: PcStyle.spaceSM),
            child: Row(children: [
              Container(
                width: 32,
                height: 32,
                decoration: BoxDecoration(color: PcStyle.containerHigh, borderRadius: BorderRadius.circular(PcStyle.radiusSM)),
                alignment: Alignment.center,
                child: Opacity(opacity: e.isMinimized ? 0.45 : 1, child: PcAppIcon(e.package, size: 22)),
              ),
              const SizedBox(width: PcStyle.spaceTile),
              Expanded(
                child: Column(mainAxisAlignment: MainAxisAlignment.center, crossAxisAlignment: CrossAxisAlignment.start, children: [
                  Text(e.label, maxLines: 1, overflow: TextOverflow.ellipsis, style: PcStyle.labelMd),
                  const SizedBox(height: 2),
                  Text(e.subtitle, maxLines: 1, overflow: TextOverflow.ellipsis, style: PcStyle.monoSm.copyWith(color: PcStyle.onSurfaceVariant)),
                ]),
              ),
              if (e.isFocused) Container(width: 6, height: 6, decoration: const BoxDecoration(shape: BoxShape.circle, color: PcStyle.active)),
            ]),
          ),
        ),
      ),
      const SizedBox(width: PcStyle.spaceXS),
      small(e.isMinimized ? 'open_in_new' : 'minimize', e.isMinimized ? 'Restore ${e.label}' : 'Minimize ${e.label}', 'toggleMinimize'),
      small(e.isMaximized ? 'filter_none' : 'crop_square', e.isMaximized ? 'Restore the size of ${e.label}' : 'Maximize ${e.label}', 'toggleMaximize'),
      small('close', 'Close ${e.label}', 'closeWindow'),
    ]);
  }
}

// MARK: App Drawer

/// The Stitch App Drawer: "All Apps · N installed", All / Pinned / System chips and the search pill
/// on top, a grid of the phone's apps below. Click opens an app (Enter opens the first match),
/// right-click pins it to the taskbar.
class AppDrawerPopover extends StatefulWidget {
  const AppDrawerPopover({super.key, required this.drawer, required this.onAction, required this.onMenu});
  final HostDrawerState drawer;
  final PcAction onAction;
  final PcMenuOpener onMenu;

  @override
  State<AppDrawerPopover> createState() => _AppDrawerPopoverState();
}

class _AppDrawerPopoverState extends State<AppDrawerPopover> {
  final _query = TextEditingController();
  final _focus = FocusNode();
  AppDrawerFilter _filter = AppDrawerFilter.all;
  int _openCount = -1;
  List<HostDrawerApp>? _keyedFor;
  List<String> _keys = const [];

  @override
  void didUpdateWidget(covariant AppDrawerPopover old) {
    super.didUpdateWidget(old);
    _reopen();
  }

  @override
  void initState() {
    super.initState();
    _reopen();
  }

  void _reopen() {
    if (widget.drawer.openCount == _openCount) return;
    _openCount = widget.drawer.openCount;
    _query.clear();
    _filter = AppDrawerFilter.all;
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (mounted) _focus.requestFocus();
    });
  }

  @override
  void dispose() {
    _query.dispose();
    _focus.dispose();
    super.dispose();
  }

  List<HostDrawerApp> _visible() {
    final d = widget.drawer;
    if (!identical(_keyedFor, d.apps)) {
      _keyedFor = d.apps;
      _keys = [for (final a in d.apps) AppDrawerSearch.key(label: a.label, package: a.package)];
    }
    final terms = AppDrawerSearch.terms(_query.text);
    if (terms.isEmpty && _filter == AppDrawerFilter.all) return d.apps;
    return [
      for (var i = 0; i < d.apps.length; i++)
        if (_filter.includes(isPinned: d.pinned.contains(d.apps[i].package), isSystem: d.apps[i].isSystem) && AppDrawerSearch.matchesTerms(terms, _keys[i])) d.apps[i],
    ];
  }

  String _chipTitle(AppDrawerFilter f) => switch (f) {
        AppDrawerFilter.all => f.title,
        AppDrawerFilter.pinned => widget.drawer.pinned.isEmpty ? f.title : '${f.title} ${widget.drawer.pinned.length}',
        AppDrawerFilter.system => () {
            final n = widget.drawer.apps.where((a) => a.isSystem).length;
            return n == 0 ? f.title : '${f.title} $n';
          }(),
      };

  @override
  Widget build(BuildContext context) {
    final d = widget.drawer;
    final visible = _visible();
    return Container(
      width: d.width,
      height: d.height,
      padding: const EdgeInsets.all(PcStyle.spaceXL),
      decoration: BoxDecoration(color: PcStyle.surface.withValues(alpha: 0.9), borderRadius: BorderRadius.circular(PcStyle.radiusXL), border: Border.all(color: PcStyle.outline)),
      child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
        Row(children: [
          Expanded(
            flex: 2,
            child: Text.rich(
              TextSpan(children: [
                TextSpan(text: 'All Apps', style: PcStyle.titleMd),
                TextSpan(text: '  ·  ${d.installedCount} installed', style: PcStyle.monoSm.copyWith(color: PcStyle.onSurfaceVariant)),
              ]),
              maxLines: 1,
              overflow: TextOverflow.ellipsis,
            ),
          ),
          const SizedBox(width: PcStyle.spaceLG),
          Container(
            height: 40,
            padding: const EdgeInsets.all(PcStyle.spaceXS),
            decoration: _pill(PcStyle.container),
            child: Row(mainAxisSize: MainAxisSize.min, children: [
              for (final f in AppDrawerFilter.values)
                PcFlatButton(
                  resting: _filter == f ? PcStyle.active : const Color(0x00000000),
                  showsHover: _filter != f,
                  onPressed: () => setState(() => _filter = f),
                  child: Container(
                    height: 32,
                    padding: const EdgeInsets.symmetric(horizontal: PcStyle.spaceMD),
                    alignment: Alignment.center,
                    child: Text(_chipTitle(f), style: PcStyle.labelMd.copyWith(color: _filter == f ? PcStyle.onActive : PcStyle.onSurfaceVariant)),
                  ),
                ),
            ]),
          ),
          const SizedBox(width: PcStyle.spaceLG),
          Flexible(
            flex: 3,
            child: Align(
              alignment: Alignment.centerRight,
              child: ConstrainedBox(constraints: const BoxConstraints(maxWidth: 320), child: _searchPill(visible.firstOrNull)),
            ),
          ),
        ]),
        const SizedBox(height: PcStyle.spaceXL),
        Expanded(child: _content(visible)),
      ]),
    );
  }

  Widget _searchPill(HostDrawerApp? first) {
    final d = widget.drawer;
    return Container(
      height: 40,
      padding: const EdgeInsets.symmetric(horizontal: PcStyle.spaceMD),
      decoration: _pill(PcStyle.container),
      child: Row(children: [
        const PixelIcon('search', size: 18, color: PcStyle.onSurfaceVariant),
        const SizedBox(width: PcStyle.spaceSM),
        Expanded(
          child: Material(
            type: MaterialType.transparency,
            child: TextField(
              controller: _query,
              focusNode: _focus,
              style: PcStyle.bodyMd,
              cursorColor: PcStyle.onSurface,
              decoration: InputDecoration(
                isDense: true,
                border: InputBorder.none,
                hintText: 'Search apps…',
                hintStyle: PcStyle.bodyMd.copyWith(color: PcStyle.onSurfaceVariant),
              ),
              onChanged: (_) => setState(() {}),
              onSubmitted: (_) {
                if (first != null) widget.onAction('launch', {'package': first.package});
              },
            ),
          ),
        ),
        if (_query.text.isNotEmpty)
          PcFlatButton(
            tooltip: 'Clear search',
            onPressed: () {
              _query.clear();
              setState(() {});
              _focus.requestFocus();
            },
            child: const SizedBox.square(dimension: 20, child: Center(child: PixelIcon('close', size: 14, color: PcStyle.onSurfaceVariant))),
          ),
        if (d.shortcutLabel != null)
          PcTooltip(
            message: d.shortcutNote ?? 'Open or close the App Drawer',
            child: Opacity(
              opacity: d.shortcutNote == null ? 1 : 0.45,
              child: Container(
                padding: const EdgeInsets.symmetric(horizontal: PcStyle.spaceSM, vertical: 2),
                decoration: _pill(PcStyle.containerHigh),
                child: Text(d.shortcutLabel!, style: PcStyle.monoSm.copyWith(color: PcStyle.onSurfaceVariant)),
              ),
            ),
          ),
      ]),
    );
  }

  Widget _empty(String title, {String? detail, bool progress = false}) => Center(
        child: Column(mainAxisSize: MainAxisSize.min, children: [
          if (progress) _spinner() else const PixelIcon('apps', size: 28, color: PcStyle.onSurfaceVariant),
          const SizedBox(height: PcStyle.spaceSM + PcStyle.spaceXS),
          Text(title, textAlign: TextAlign.center, style: PcStyle.titleSm),
          if (detail != null && detail.isNotEmpty) ...[
            const SizedBox(height: PcStyle.spaceSM),
            Text(detail, textAlign: TextAlign.center, style: PcStyle.bodyMd.copyWith(color: PcStyle.onSurfaceVariant)),
          ],
        ]),
      );

  Widget _content(List<HostDrawerApp> visible) {
    final d = widget.drawer;
    if (d.apps.isEmpty) {
      return d.isLoading ? _empty("Loading the phone's apps…", progress: true) : _empty('Connect Conduit on the phone to list its apps', detail: d.catalogError);
    }
    if (visible.isEmpty) {
      final noQuery = AppDrawerSearch.terms(_query.text).isEmpty;
      if (_filter == AppDrawerFilter.pinned && noQuery) return _empty('No pinned apps yet', detail: 'Right-click an app and choose Pin to Taskbar.');
      if (_filter == AppDrawerFilter.system && noQuery) return _empty('No system apps listed', detail: 'Refresh the app list from the Apps tab.');
      return _empty('No apps match “${_query.text.trim()}”',
          detail: _filter == AppDrawerFilter.pinned ? 'Only pinned apps are shown.' : (_filter == AppDrawerFilter.system ? 'Only system apps are shown.' : null));
    }
    return GridView.builder(
      padding: const EdgeInsets.symmetric(vertical: PcStyle.spaceXS),
      gridDelegate: const SliverGridDelegateWithMaxCrossAxisExtent(maxCrossAxisExtent: 128, mainAxisSpacing: PcStyle.spaceXL, crossAxisSpacing: PcStyle.spaceLG, mainAxisExtent: 86),
      itemCount: visible.length,
      itemBuilder: (context, i) => _DrawerTile(app: visible[i], isPinned: d.pinned.contains(visible[i].package), pinnedFull: d.pinnedFull, onAction: widget.onAction, onMenu: widget.onMenu),
    );
  }
}

class _DrawerTile extends StatefulWidget {
  const _DrawerTile({required this.app, required this.isPinned, required this.pinnedFull, required this.onAction, required this.onMenu});
  final HostDrawerApp app;
  final bool isPinned;
  final bool pinnedFull;
  final PcAction onAction;
  final PcMenuOpener onMenu;

  @override
  State<_DrawerTile> createState() => _DrawerTileState();
}

class _DrawerTileState extends State<_DrawerTile> {
  bool _hover = false;

  @override
  Widget build(BuildContext context) {
    final a = widget.app;
    final p = {'package': a.package};
    return PcTooltip(
      message: widget.isPinned ? '${a.label} (pinned to the taskbar)' : a.label,
      child: MouseRegion(
        cursor: SystemMouseCursors.click,
        onEnter: (_) => setState(() => _hover = true),
        onExit: (_) => setState(() => _hover = false),
        child: GestureDetector(
          behavior: HitTestBehavior.opaque,
          onTap: () => widget.onAction('launch', p),
          onSecondaryTapUp: (d) => widget.onMenu(d.globalPosition, [
            if (widget.isPinned)
              PcMenuItem('Unpin from Taskbar', action: 'togglePin', args: p)
            else if (widget.pinnedFull)
              const PcMenuItem('Pinned apps full', enabled: false)
            else
              PcMenuItem('Pin to Taskbar', action: 'togglePin', args: p),
          ]),
          child: Column(children: [
            AnimatedContainer(
              duration: PcStyle.fast,
              width: 56,
              height: 56,
              decoration: BoxDecoration(
                color: _hover ? PcStyle.containerHover : PcStyle.container,
                borderRadius: BorderRadius.circular(PcStyle.radiusLG),
                border: Border.all(color: PcStyle.outline),
              ),
              child: Stack(children: [
                Center(child: PcAppIcon(a.package, size: 36)),
                if (widget.isPinned)
                  Positioned(
                    top: 6,
                    right: 6,
                    child: Container(width: 6, height: 6, decoration: const BoxDecoration(shape: BoxShape.circle, color: PcStyle.active)),
                  ),
              ]),
            ),
            const SizedBox(height: PcStyle.spaceSM),
            Text(a.label, maxLines: 1, overflow: TextOverflow.ellipsis, textAlign: TextAlign.center, style: PcStyle.labelMd),
          ]),
        ),
      ),
    );
  }
}

// MARK: Notifications

/// The bell's popover: the phone's active notifications, newest first, with inline Reply (when
/// the app offers it) and Dismiss. Drafts live only here and are dropped when it closes.
class NotificationsPopover extends StatefulWidget {
  const NotificationsPopover({super.key, required this.model, required this.onAction});

  static const width = 360.0;
  static const maxListHeight = 400.0;

  final HostNotificationsState model;
  final PcAction onAction;

  @override
  State<NotificationsPopover> createState() => _NotificationsPopoverState();
}

class _NotificationsPopoverState extends State<NotificationsPopover> {
  String? _replyingKey;
  final _reply = TextEditingController();
  final _focus = FocusNode();

  @override
  void didUpdateWidget(covariant NotificationsPopover old) {
    super.didUpdateWidget(old);
    final key = _replyingKey;
    if (key != null && (widget.model.sentKeys.contains(key) || !widget.model.cards.any((c) => c.key == key))) _cancelReply();
  }

  @override
  void dispose() {
    _reply.clear();
    _reply.dispose();
    _focus.dispose();
    super.dispose();
  }

  void _startReply(String key) {
    setState(() {
      if (_replyingKey != key) _reply.clear();
      _replyingKey = key;
    });
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (mounted) _focus.requestFocus();
    });
  }

  void _cancelReply() {
    _reply.clear();
    if (mounted) setState(() => _replyingKey = null);
  }

  void _send(String key) {
    final text = _reply.text;
    if (text.trim().isEmpty) return;
    widget.onAction('reply', {'key': key, 'text': text});
  }

  @override
  Widget build(BuildContext context) {
    final m = widget.model;
    return Container(
      width: NotificationsPopover.width,
      padding: const EdgeInsets.all(PcStyle.spaceLG),
      decoration: _card(),
      child: Column(mainAxisSize: MainAxisSize.min, crossAxisAlignment: CrossAxisAlignment.start, children: [
        Row(crossAxisAlignment: CrossAxisAlignment.baseline, textBaseline: TextBaseline.alphabetic, children: [
          Text('Notifications', style: PcStyle.titleMd),
          if (m.cards.isNotEmpty) ...[const SizedBox(width: PcStyle.spaceSM), Text('${m.cards.length}', style: PcStyle.monoSm.copyWith(color: PcStyle.onSurfaceVariant))],
        ]),
        if (m.listenerNote != null) ...[
          const SizedBox(height: PcStyle.spaceMD),
          Container(
            padding: const EdgeInsets.symmetric(horizontal: PcStyle.spaceMD, vertical: PcStyle.spaceSM),
            decoration: BoxDecoration(color: PcStyle.containerHigh, borderRadius: BorderRadius.circular(PcStyle.radiusMD)),
            child: Row(children: [
              const PixelIcon('notifications_off', size: 16, color: PcStyle.onSurfaceVariant),
              const SizedBox(width: PcStyle.spaceSM),
              Expanded(child: Text(m.listenerNote!, style: PcStyle.labelMd.copyWith(color: PcStyle.onSurfaceVariant))),
            ]),
          ),
        ],
        const SizedBox(height: PcStyle.spaceMD),
        if (m.cards.isEmpty)
          Padding(
            padding: const EdgeInsets.symmetric(vertical: PcStyle.spaceXL),
            child: Center(
              child: Column(mainAxisSize: MainAxisSize.min, children: [
                const PixelIcon('notifications', size: 24, color: PcStyle.onSurfaceVariant),
                const SizedBox(height: PcStyle.spaceSM),
                Text('No notifications', style: PcStyle.titleSm),
              ]),
            ),
          )
        else
          ConstrainedBox(
            constraints: const BoxConstraints(maxHeight: NotificationsPopover.maxListHeight),
            child: SingleChildScrollView(
              child: Column(mainAxisSize: MainAxisSize.min, children: [
                for (var i = 0; i < m.cards.length; i++) ...[
                  if (i > 0) const SizedBox(height: PcStyle.spaceSM),
                  _cardView(m.cards[i]),
                ],
              ]),
            ),
          ),
      ]),
    );
  }

  static String _time(int ms) {
    final t = DateTime.fromMillisecondsSinceEpoch(ms);
    final h = t.hour % 12 == 0 ? 12 : t.hour % 12;
    return '$h:${t.minute.toString().padLeft(2, '0')} ${t.hour < 12 ? 'AM' : 'PM'}';
  }

  Widget _pillButton(String title, VoidCallback onPressed, {bool enabled = true}) => Container(
        decoration: const ShapeDecoration(shape: StadiumBorder(side: BorderSide(color: PcStyle.outline))),
        child: PcFlatButton(
          resting: PcStyle.container,
          enabled: enabled,
          onPressed: onPressed,
          child: Container(height: 28, padding: const EdgeInsets.symmetric(horizontal: PcStyle.spaceMD), alignment: Alignment.center, child: Text(title, style: PcStyle.labelMd)),
        ),
      );

  Widget _cardView(HostCard c) {
    final busy = widget.model.busyKeys.contains(c.key);
    final replying = _replyingKey == c.key;
    final error = widget.model.errors[c.key];
    return Container(
      padding: const EdgeInsets.all(PcStyle.spaceMD),
      decoration: _card(color: PcStyle.containerHigh, radius: PcStyle.radiusLG, alpha: 0.7),
      child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
        Row(children: [
          PcAppIcon(c.package, size: 16),
          const SizedBox(width: PcStyle.spaceSM),
          Expanded(child: Text(c.appLabel, maxLines: 1, overflow: TextOverflow.ellipsis, style: PcStyle.labelSm.copyWith(color: PcStyle.onSurfaceVariant))),
          Text(_time(c.postTimeMs), style: PcStyle.monoSm.copyWith(color: PcStyle.onSurfaceVariant)),
        ]),
        if (c.title.isNotEmpty) ...[
          const SizedBox(height: PcStyle.spaceSM),
          Text(c.title, maxLines: 2, overflow: TextOverflow.ellipsis, style: PcStyle.titleSm.copyWith(color: c.redacted ? PcStyle.onSurfaceVariant : PcStyle.onSurface)),
        ],
        if (c.text.isNotEmpty) ...[
          const SizedBox(height: PcStyle.spaceSM),
          Text(c.text, maxLines: 4, overflow: TextOverflow.ellipsis, style: PcStyle.bodyMd.copyWith(color: PcStyle.onSurfaceVariant)),
        ],
        if (replying) ...[
          const SizedBox(height: PcStyle.spaceSM),
          Container(
            height: 36,
            padding: const EdgeInsets.only(left: PcStyle.spaceMD, right: PcStyle.spaceXS),
            decoration: _pill(PcStyle.container),
            child: Row(children: [
              Expanded(
                child: Material(
                  type: MaterialType.transparency,
                  child: TextField(
                    controller: _reply,
                    focusNode: _focus,
                    enabled: !busy,
                    style: PcStyle.bodyMd,
                    cursorColor: PcStyle.onSurface,
                    decoration: InputDecoration(isDense: true, border: InputBorder.none, hintText: 'Reply…', hintStyle: PcStyle.bodyMd.copyWith(color: PcStyle.onSurfaceVariant)),
                    onChanged: (_) => setState(() {}),
                    onSubmitted: (_) => _send(c.key),
                  ),
                ),
              ),
              PcFlatButton(
                resting: PcStyle.active,
                showsHover: false,
                tooltip: 'Send',
                enabled: !busy && _reply.text.trim().isNotEmpty,
                onPressed: () => _send(c.key),
                child: const SizedBox.square(dimension: 28, child: Center(child: PixelIcon('send', size: 14, filled: true, color: PcStyle.onActive))),
              ),
            ]),
          ),
        ],
        const SizedBox(height: PcStyle.spaceSM),
        Row(children: [
          if (c.canReply) ...[
            replying ? _pillButton('Cancel', _cancelReply, enabled: !busy) : _pillButton('Reply', () => _startReply(c.key), enabled: !busy),
            const SizedBox(width: PcStyle.spaceSM),
          ],
          if (!c.isOngoing) ...[
            _pillButton('Dismiss', () => widget.onAction('dismissNotification', {'key': c.key}), enabled: !busy),
            const SizedBox(width: PcStyle.spaceSM),
          ],
          if (busy) ...[_spinner(), const SizedBox(width: PcStyle.spaceSM)],
          if (error != null) Expanded(child: Text(error, maxLines: 2, overflow: TextOverflow.ellipsis, style: PcStyle.labelSm.copyWith(color: PcStyle.onSurfaceVariant))),
        ]),
      ]),
    );
  }
}

// MARK: Quick Settings

String _confirmMessage(String c) => switch (c) {
      'wifiOff' => 'PC Mode reaches the phone over Wi-Fi. Turning Wi-Fi off ends this session.',
      'airplaneOn' => 'PC Mode reaches the phone over Wi-Fi. Airplane mode turns Wi-Fi off and ends this session.',
      _ => 'PC Mode reaches the phone through its Mobile Hotspot. Turning Wi-Fi on can stop the hotspot and end this session.',
    };

String _confirmTitle(String c) => switch (c) {
      'wifiOff' => 'Turn Off Wi-Fi',
      'airplaneOn' => 'Turn On Airplane Mode',
      _ => 'Turn On Wi-Fi',
    };

/// Stitch's Quick Settings card, wired only to what Conduit can really do: device header with
/// Settings and Stop PC Mode, Now Playing and Route pills, a card of circular toggles in three
/// groups, and the media volume bar with − / + keys.
class QuickSettingsPopover extends StatelessWidget {
  const QuickSettingsPopover({super.key, required this.model, required this.onAction});

  static const width = 384.0;

  final HostQuickSettingsState model;
  final PcAction onAction;

  void _qs(String what, [Map<String, Object?> extra = const {}]) => onAction('qs', {'what': what, ...extra});

  @override
  Widget build(BuildContext context) {
    final m = model;
    return Container(
      width: width,
      padding: const EdgeInsets.all(PcStyle.spaceLG),
      decoration: _card(),
      child: Column(mainAxisSize: MainAxisSize.min, crossAxisAlignment: CrossAxisAlignment.start, children: [
        _header(m),
        const SizedBox(height: PcStyle.spaceMD),
        Row(children: [Expanded(child: _nowPlaying(m)), const SizedBox(width: PcStyle.spaceSM), Expanded(child: _route(m))]),
        const SizedBox(height: PcStyle.spaceMD),
        _toggleCard(m),
        if (m.confirmation != null) ...[const SizedBox(height: PcStyle.spaceMD), _confirmCard(m.confirmation!)],
        const SizedBox(height: PcStyle.spaceMD),
        _volume(m),
        if (m.message != null) ...[
          const SizedBox(height: PcStyle.spaceMD),
          Padding(
            padding: const EdgeInsets.symmetric(horizontal: PcStyle.spaceXS),
            child: Text(m.message!, maxLines: 3, overflow: TextOverflow.ellipsis, style: PcStyle.labelSm.copyWith(color: PcStyle.onSurfaceVariant)),
          ),
        ],
      ]),
    );
  }

  Widget _circleButton(String icon, String title, VoidCallback onPressed) => Container(
        decoration: const ShapeDecoration(shape: CircleBorder(side: BorderSide(color: PcStyle.outline))),
        child: PcFlatButton(
          resting: PcStyle.containerHigh,
          tooltip: title,
          onPressed: onPressed,
          child: SizedBox.square(dimension: 32, child: Center(child: PixelIcon(icon, size: 16, color: PcStyle.onSurface))),
        ),
      );

  Widget _header(HostQuickSettingsState m) => Row(children: [
        Container(
          width: 32,
          height: 32,
          decoration: const ShapeDecoration(color: PcStyle.containerHigh, shape: CircleBorder(side: BorderSide(color: PcStyle.outline))),
          child: const Center(child: PixelIcon('smartphone', size: 16, color: PcStyle.onSurface)),
        ),
        const SizedBox(width: PcStyle.spaceSM),
        Expanded(
          child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
            Text(m.deviceModel, maxLines: 1, overflow: TextOverflow.ellipsis, style: PcStyle.titleSm),
            if (m.statusLine.isNotEmpty) Text(m.statusLine, maxLines: 1, style: PcStyle.monoSm.copyWith(color: PcStyle.onSurfaceVariant)),
          ]),
        ),
        _circleButton('settings', 'Conduit Settings', () => _qs('openSettings')),
        const SizedBox(width: PcStyle.spaceSM),
        _circleButton('power_settings_new', 'Stop PC Mode', () => _qs('stop')),
      ]);

  Widget _nowPlaying(HostQuickSettingsState m) {
    final t = m.nowPlaying;
    Widget media(String icon, String title, bool enabled, String what) => PcFlatButton(
          tooltip: title,
          enabled: enabled,
          onPressed: () => _qs(what),
          child: SizedBox.square(dimension: 26, child: Center(child: PixelIcon(icon, size: 16, filled: true, color: enabled ? PcStyle.onSurface : PcStyle.onSurfaceVariant.withValues(alpha: 0.5)))),
        );
    return Container(
      padding: EdgeInsets.only(left: PcStyle.spaceXS, top: PcStyle.spaceXS, bottom: PcStyle.spaceXS, right: t == null ? PcStyle.spaceMD : PcStyle.spaceXS),
      decoration: _pill(PcStyle.containerHigh),
      child: Row(children: [
        PcFlatButton(
          resting: t == null ? PcStyle.container : PcStyle.active,
          showsHover: false,
          enabled: t != null,
          tooltip: t?.isPlaying == true ? 'Pause' : 'Play',
          onPressed: () => _qs('mediaPlayPause'),
          child: SizedBox.square(
            dimension: 32,
            child: Center(child: PixelIcon(t?.isPlaying == true ? 'pause' : 'play_arrow', size: 16, filled: true, color: t == null ? PcStyle.onSurfaceVariant : PcStyle.onActive)),
          ),
        ),
        const SizedBox(width: PcStyle.spaceSM),
        Expanded(
          child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
            Text(t?.title ?? 'Nothing playing', maxLines: 1, overflow: TextOverflow.ellipsis, style: PcStyle.labelMd.copyWith(color: t == null ? PcStyle.onSurfaceVariant : PcStyle.onSurface)),
            if (t != null && t.artist.isNotEmpty) Text(t.artist, maxLines: 1, overflow: TextOverflow.ellipsis, style: PcStyle.labelSm.copyWith(color: PcStyle.onSurfaceVariant)),
          ]),
        ),
        if (t != null) ...[media('skip_previous', 'Previous', t.canPrevious, 'mediaPrev'), media('skip_next', 'Next', t.canNext, 'mediaNext')],
      ]),
    );
  }

  Widget _route(HostQuickSettingsState m) => PcTooltip(
        message: m.displayLine == null ? m.routeText : '${m.routeText}\n${m.displayLine}',
        child: Container(
          padding: const EdgeInsets.only(left: PcStyle.spaceXS, top: PcStyle.spaceXS, bottom: PcStyle.spaceXS, right: PcStyle.spaceMD),
          decoration: _pill(PcStyle.containerHigh),
          child: Row(children: [
            Container(
              width: 32,
              height: 32,
              decoration: BoxDecoration(shape: BoxShape.circle, color: m.isConnected ? PcStyle.active : PcStyle.container),
              child: Center(child: PixelIcon(m.routeIcon, size: 16, filled: true, color: m.isConnected ? PcStyle.onActive : PcStyle.onSurfaceVariant)),
            ),
            const SizedBox(width: PcStyle.spaceSM),
            Expanded(
              child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
                Text(m.routeText, maxLines: 1, overflow: TextOverflow.ellipsis, style: PcStyle.labelMd.copyWith(color: m.isConnected ? PcStyle.onSurface : PcStyle.onSurfaceVariant)),
                if (m.displayLine != null)
                  FittedBox(fit: BoxFit.scaleDown, alignment: Alignment.centerLeft, child: Text(m.displayLine!, maxLines: 1, style: PcStyle.monoSm.copyWith(color: PcStyle.onSurfaceVariant))),
              ]),
            ),
          ]),
        ),
      );

  Widget _section(String title, List<Widget> tiles) => Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
        Padding(padding: const EdgeInsets.only(left: PcStyle.spaceXS), child: Text(title, style: PcStyle.labelSm.copyWith(color: PcStyle.onSurfaceVariant))),
        const SizedBox(height: PcStyle.spaceSM),
        LayoutBuilder(builder: (context, c) {
          final w = (c.maxWidth - 3 * PcStyle.spaceSM) / 4;
          return Wrap(spacing: PcStyle.spaceSM, runSpacing: PcStyle.spaceMD, children: [for (final t in tiles) SizedBox(width: w, child: t)]);
        }),
      ]);

  Widget _system(HostQuickSettingsState m, PhoneSystemToggle t, String on, String off, {String? title}) {
    final value = m.toggles[t.name];
    final known = m.systemLoaded && value != null;
    final name = title ?? t.title;
    return QuickToggle(
      icon: value == false ? off : on,
      title: name,
      isOn: value == true,
      isPending: m.pending.contains(t.name),
      isEnabled: known,
      help: known ? '$name is ${value == true ? 'on' : 'off'} on the phone' : (m.systemLoaded ? "Couldn't read $name from the phone" : 'Reading the phone…'),
      onPressed: () => _qs('toggleSystem', {'toggle': t.name}),
    );
  }

  Widget _toggleCard(HostQuickSettingsState m) {
    final ringer = PhoneRingerMode.values.where((r) => r.name == m.ringer).firstOrNull;
    final ringerKnown = m.systemLoaded && ringer != null;
    return Container(
      padding: const EdgeInsets.all(PcStyle.spaceMD),
      decoration: _card(color: PcStyle.containerHigh, radius: PcStyle.radiusLG, alpha: 0.7),
      child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
        _section('Connectivity', [
          _system(m, PhoneSystemToggle.wifi, 'wifi', 'wifi_off'),
          _system(m, PhoneSystemToggle.mobileData, 'signal_cellular_alt', 'mobiledata_off'),
          _system(m, PhoneSystemToggle.bluetooth, 'bluetooth', 'bluetooth_disabled'),
          _system(m, PhoneSystemToggle.airplane, 'airplanemode_active', 'airplanemode_inactive', title: 'Airplane Mode'),
        ]),
        const SizedBox(height: PcStyle.spaceMD),
        _section('Modes & Sound', [
          QuickToggle(
            icon: ringer == PhoneRingerMode.vibrate ? 'vibration' : (ringer == PhoneRingerMode.silent ? 'volume_off' : 'ring_volume'),
            title: ringer?.title ?? 'Ringer',
            isOn: ringer == PhoneRingerMode.normal || ringer == PhoneRingerMode.vibrate,
            isPending: m.ringerPending,
            isEnabled: ringerKnown,
            help: ringer == null ? (m.systemLoaded ? "Couldn't read the ringer from the phone" : 'Reading the phone…') : 'Ringer: ${ringer.title}. Click for ${ringer.next.title}.',
            onPressed: () => _qs('cycleRinger'),
          ),
          _system(m, PhoneSystemToggle.doNotDisturb, 'do_not_disturb_on', 'do_not_disturb_on'),
          _system(m, PhoneSystemToggle.location, 'location_on', 'location_off'),
        ]),
        const SizedBox(height: PcStyle.spaceMD),
        _section('Conduit', [
          QuickToggle(
            icon: m.screenshot == 'copied' ? 'check' : 'screenshot',
            title: 'Screenshot',
            isOn: m.screenshot == 'copied',
            isBusy: m.screenshot == 'capturing',
            help: "Copy the PC Mode screen to this PC's clipboard",
            onPressed: () => _qs('screenshot'),
          ),
          QuickToggle(
            icon: 'mobile_off',
            title: 'Screen Off',
            isOn: m.screenOff,
            help: m.screenOff ? 'Turn the phone screen back on' : 'Turn the phone screen off while PC Mode runs',
            onPressed: () => _qs('screenOff'),
          ),
          QuickToggle(
            icon: 'content_paste',
            title: 'Clipboard Sync',
            isOn: m.clipboardSync,
            help: m.clipboardSync ? 'Clipboard Sync is on' : 'Clipboard Sync is off',
            onPressed: () => _qs('clipboardSync'),
          ),
          QuickToggle(
            icon: m.mount == 'mounted' ? 'eject' : 'folder',
            title: 'Mount in Explorer',
            isOn: m.mount == 'mounted',
            isBusy: m.mount == 'busy',
            isEnabled: m.mount != 'unavailable',
            help: switch (m.mount) {
              'unmounted' => 'Mount the phone in Explorer',
              'busy' => 'Working…',
              'mounted' => 'Eject the phone from Explorer',
              _ => 'Mount in Explorer is not available on Windows yet',
            },
            onPressed: () => _qs('mount'),
          ),
          QuickToggle(
            icon: 'auto_awesome_mosaic',
            title: 'Auto-Tile',
            isOn: m.autoTile,
            help: 'Re-tile when a window opens, closes or is minimized while a layout is active',
            onPressed: () => _qs('autoTile'),
          ),
          QuickToggle(
            icon: 'qr_code_scanner',
            title: 'QR Scanner',
            isOn: false,
            isEnabled: m.qrScannerLabel != null,
            help: m.qrScannerLabel == null ? 'No QR scanner or camera app found on the phone' : 'Open ${m.qrScannerLabel} on the PC Mode desktop',
            onPressed: () => _qs('qrScanner'),
          ),
          QuickToggle(
            icon: m.floatingAlerts ? 'notifications_active' : 'notifications_off',
            title: 'Alerts',
            isOn: m.floatingAlerts,
            help: m.floatingAlerts ? 'Floating phone alerts are on' : 'Floating phone alerts are off',
            onPressed: () => _qs('floatingAlerts'),
          ),
        ]),
      ]),
    );
  }

  Widget _confirmCard(String c) => Container(
        padding: const EdgeInsets.all(PcStyle.spaceMD),
        decoration: _card(color: PcStyle.containerHigh, radius: PcStyle.radiusLG, alpha: 1),
        child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
          Row(crossAxisAlignment: CrossAxisAlignment.start, children: [
            const PixelIcon('warning', size: 16, filled: true, color: PcStyle.onSurface),
            const SizedBox(width: PcStyle.spaceSM),
            Expanded(child: Text(_confirmMessage(c), style: PcStyle.labelMd)),
          ]),
          const SizedBox(height: PcStyle.spaceSM),
          Row(mainAxisAlignment: MainAxisAlignment.end, children: [
            PcFlatButton(
              resting: PcStyle.container,
              onPressed: () => _qs('cancel'),
              child: Container(height: 28, padding: const EdgeInsets.symmetric(horizontal: PcStyle.spaceMD), alignment: Alignment.center, child: Text('Cancel', style: PcStyle.labelMd)),
            ),
            const SizedBox(width: PcStyle.spaceSM),
            PcFlatButton(
              resting: PcStyle.active,
              showsHover: false,
              onPressed: () => _qs('confirm'),
              child: Container(
                height: 28,
                padding: const EdgeInsets.symmetric(horizontal: PcStyle.spaceMD),
                alignment: Alignment.center,
                child: Text(_confirmTitle(c), style: PcStyle.labelMd.copyWith(color: PcStyle.onActive)),
              ),
            ),
          ]),
        ]),
      );

  Widget _volume(HostQuickSettingsState m) {
    final v = m.volumeLevel == null ? null : MediaVolume(level: m.volumeLevel!, min: m.volumeMin, max: m.volumeMax);
    final fraction = v == null ? 0.0 : PcModeTrayText.volumeFraction(v);
    Widget step(String icon, String title, bool up) => PcFlatButton(
          tooltip: title,
          onPressed: () => _qs('volume', {'up': up}),
          child: SizedBox.square(dimension: 28, child: Center(child: PixelIcon(icon, size: 16, color: PcStyle.onSurface))),
        );
    return Container(
      padding: const EdgeInsets.only(left: PcStyle.spaceXS, top: PcStyle.spaceXS, bottom: PcStyle.spaceXS, right: PcStyle.spaceMD),
      decoration: _pill(PcStyle.containerHigh),
      child: Row(children: [
        Container(
          width: 32,
          height: 32,
          decoration: const BoxDecoration(shape: BoxShape.circle, color: PcStyle.active),
          child: const Center(child: PixelIcon('music_note', size: 16, filled: true, color: PcStyle.onActive)),
        ),
        const SizedBox(width: PcStyle.spaceSM),
        step('remove', 'Volume down', false),
        const SizedBox(width: PcStyle.spaceSM),
        Expanded(
          child: Semantics(
            label: 'Media volume',
            value: v == null ? 'unknown' : PcModeTrayText.volumeLabel(v),
            child: LayoutBuilder(
              builder: (context, c) => Container(
                height: 10,
                decoration: const ShapeDecoration(color: PcStyle.container, shape: StadiumBorder()),
                alignment: Alignment.centerLeft,
                child: AnimatedContainer(duration: PcStyle.fast, width: c.maxWidth * fraction, decoration: const ShapeDecoration(color: PcStyle.active, shape: StadiumBorder())),
              ),
            ),
          ),
        ),
        const SizedBox(width: PcStyle.spaceSM),
        step('add', 'Volume up', true),
        const SizedBox(width: PcStyle.spaceSM),
        SizedBox(
          width: 34,
          child: Text(v == null ? '—' : PcModeTrayText.volumeLabel(v), textAlign: TextAlign.right, style: PcStyle.monoSm.copyWith(color: PcStyle.onSurfaceVariant)),
        ),
      ]),
    );
  }
}

/// One toggle: a 40 px circle (white with a dark glyph when on, #18181B with a hairline when off)
/// over a caption. A change the phone has not confirmed yet shows a dashed-looking ring.
class QuickToggle extends StatefulWidget {
  const QuickToggle({
    super.key,
    required this.icon,
    required this.title,
    required this.isOn,
    required this.help,
    required this.onPressed,
    this.isBusy = false,
    this.isPending = false,
    this.isEnabled = true,
  });

  final String icon;
  final String title;
  final bool isOn;
  final bool isBusy;
  final bool isPending;
  final bool isEnabled;
  final String help;
  final VoidCallback onPressed;

  @override
  State<QuickToggle> createState() => _QuickToggleState();
}

class _QuickToggleState extends State<QuickToggle> {
  bool _hover = false;

  @override
  Widget build(BuildContext context) {
    final w = widget;
    final hot = _hover && w.isEnabled;
    final enabled = w.isEnabled && !w.isBusy;
    return PcTooltip(
      message: w.help,
      child: MouseRegion(
        cursor: enabled ? SystemMouseCursors.click : MouseCursor.defer,
        onEnter: (_) => setState(() => _hover = true),
        onExit: (_) => setState(() => _hover = false),
        child: GestureDetector(
          behavior: HitTestBehavior.opaque,
          onTap: enabled ? w.onPressed : null,
          child: Opacity(
            opacity: w.isEnabled ? 1 : 0.5,
            child: Column(children: [
              Container(
                width: 46,
                height: 46,
                decoration: w.isPending ? const ShapeDecoration(shape: CircleBorder(side: BorderSide(color: PcStyle.onSurfaceVariant, width: 1.5))) : null,
                alignment: Alignment.center,
                child: AnimatedContainer(
                  duration: PcStyle.normal,
                  width: 40,
                  height: 40,
                  decoration: ShapeDecoration(
                    color: w.isOn ? PcStyle.active : (hot ? PcStyle.containerHover : PcStyle.container),
                    shape: CircleBorder(side: w.isOn ? BorderSide.none : const BorderSide(color: PcStyle.outline)),
                  ),
                  child: Center(
                    child: w.isBusy
                        ? _spinner()
                        : PixelIcon(w.icon, size: 18, filled: w.isOn, color: w.isOn ? PcStyle.onActive : (hot ? PcStyle.onSurface : PcStyle.onSurfaceVariant)),
                  ),
                ),
              ),
              const SizedBox(height: PcStyle.spaceXS),
              Text(w.title, maxLines: 2, textAlign: TextAlign.center, style: PcStyle.labelSm.copyWith(color: w.isOn ? PcStyle.onSurface : PcStyle.onSurfaceVariant)),
            ]),
          ),
        ),
      ),
    );
  }
}

// MARK: Toast and menus

/// A failed PC Mode action in a dark pill above the taskbar: error glyph and up to two lines.
class TaskbarToast extends StatelessWidget {
  const TaskbarToast({super.key, required this.message});
  final String message;

  @override
  Widget build(BuildContext context) => Container(
        constraints: const BoxConstraints(minHeight: 40, maxWidth: 520),
        padding: const EdgeInsets.symmetric(horizontal: PcStyle.spaceLG, vertical: PcStyle.spaceSM + 2),
        decoration: BoxDecoration(color: PcStyle.containerHigh.withValues(alpha: 0.96), borderRadius: BorderRadius.circular(20), border: Border.all(color: PcStyle.outline)),
        child: Row(mainAxisSize: MainAxisSize.min, children: [
          const PixelIcon('error', size: 16, filled: true, color: PcStyle.onSurface),
          const SizedBox(width: PcStyle.spaceSM),
          Flexible(child: Text(message, maxLines: 2, overflow: TextOverflow.ellipsis, style: PcStyle.labelMd)),
        ]),
      );
}

/// A context / overflow menu in the PC Mode style.
class PcMenu extends StatelessWidget {
  const PcMenu({super.key, required this.items, required this.onSelect});
  final List<PcMenuItem?> items;
  final void Function(PcMenuItem item) onSelect;

  static const width = 220.0;

  @override
  Widget build(BuildContext context) => Container(
        width: width,
        padding: const EdgeInsets.all(PcStyle.spaceXS),
        decoration: _card(radius: PcStyle.radiusMD, alpha: 0.98),
        child: Column(mainAxisSize: MainAxisSize.min, crossAxisAlignment: CrossAxisAlignment.stretch, children: [
          for (final item in items)
            if (item == null)
              Container(height: 1, margin: const EdgeInsets.symmetric(vertical: PcStyle.spaceXS), color: PcStyle.outline)
            else
              PcFlatButton(
                radius: PcStyle.radiusSM,
                enabled: item.enabled,
                onPressed: () => onSelect(item),
                child: Container(
                  height: 30,
                  padding: const EdgeInsets.symmetric(horizontal: PcStyle.spaceSM),
                  alignment: Alignment.centerLeft,
                  child: Text(item.title, maxLines: 1, overflow: TextOverflow.ellipsis, style: PcStyle.labelMd),
                ),
              ),
        ]),
      );
}
