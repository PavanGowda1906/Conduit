// AppSettings <-> JSON for the preferences file. Reading is forgiving: a missing, unknown or damaged value falls
// back to its default, so an older or newer build never loses the other settings. Holds no secrets.

import 'models.dart';

Map<String, Object?> settingsToJson(AppSettings s) => {
      'schemaVersion': s.schemaVersion,
      'activePhoneId': s.activePhoneId,
      'onboardingDone': s.onboardingDone,
      'connection': {
        'transportMode': s.connection.transportMode.name,
        'useNetworkCable': s.connection.useNetworkCable,
        'cableInterfaceIndex': s.connection.cableInterfaceIndex,
        'wirelessScrcpyEnabled': s.connection.wirelessScrcpyEnabled,
        'hideSensitiveApps': s.connection.hideSensitiveApps,
        'notificationRules': {for (final e in s.connection.notificationRules.entries) e.key: e.value.name},
      },
      'alerts': {
        'overlayEnabled': s.alerts.overlayEnabled,
        'overlayPosition': s.alerts.overlayPosition.name,
        'overlayTimeoutMs': s.alerts.overlayTimeout.inMilliseconds,
        'focusModeBehavior': s.alerts.focusModeBehavior.name,
        'callOverlayEnabled': s.alerts.callOverlayEnabled,
        'genericSystemToast': s.alerts.genericSystemToast,
        'otpActions': s.alerts.otpActions,
      },
      'clipboard': {'syncEnabled': s.clipboard.syncEnabled},
      'files': {'incomingFolder': s.files.incomingFolder, 'confirmDelete': s.files.confirmDelete},
      'mirror': {
        'keepAwake': s.mirror.keepAwake,
        'engine': s.mirror.engine.name,
        'options': {
          'maxSize': s.mirror.options.maxSize,
          'bitrate': s.mirror.options.bitrate,
          'maxFps': s.mirror.options.maxFps,
          'rotation': s.mirror.options.rotation?.name,
          'screenOff': s.mirror.options.screenOff,
          'stayAwake': s.mirror.options.stayAwake,
          'showTouches': s.mirror.options.showTouches,
          'engine': s.mirror.options.engine.name,
        },
      },
      'shell': {
        'startMinimized': s.shell.startMinimized,
        'startOnLogin': s.shell.startOnLogin,
        'closeToTray': s.shell.closeToTray,
        'mediaControls': s.shell.mediaControls,
        'jumpList': s.shell.jumpList,
        'taskbarBadge': s.shell.taskbarBadge,
        'hotkeys': [for (final h in s.shell.hotkeys) {'actionId': h.actionId, 'chord': h.chord, 'enabled': h.enabled}],
      },
      'appearance': {
        'look': s.appearance.look.name,
        'themeId': s.appearance.themeId,
        'reduceMotion': s.appearance.reduceMotion,
        'compact': s.appearance.compact,
        'colorMode': s.appearance.colorMode.name,
        'glassTint': s.appearance.glassTint,
      },
      'advanced': {
        'vaultLockEnabled': s.advanced.vaultLockEnabled,
        'bleProximityLock': s.advanced.bleProximityLock,
        'proximityGraceSeconds': s.advanced.proximityGraceSeconds,
      },
    };

AppSettings settingsFromJson(Object? json) {
  const d = AppSettings();
  final r = _Reader(json);
  final connection = r.section('connection');
  final alerts = r.section('alerts');
  final files = r.section('files');
  final mirror = r.section('mirror');
  final options = mirror.section('options');
  final shell = r.section('shell');
  final look = r.section('appearance');
  final advanced = r.section('advanced');
  final rules = connection.section('notificationRules');
  return AppSettings(
    activePhoneId: r.maybe<String>('activePhoneId'),
    onboardingDone: r.get('onboardingDone', d.onboardingDone),
    connection: ConnectionSettings(
      transportMode: connection.name('transportMode', TransportMode.values) ?? d.connection.transportMode,
      useNetworkCable: connection.get('useNetworkCable', d.connection.useNetworkCable),
      cableInterfaceIndex: connection.maybe<int>('cableInterfaceIndex'),
      wirelessScrcpyEnabled: connection.maybe<bool>('wirelessScrcpyEnabled'),
      hideSensitiveApps: connection.get('hideSensitiveApps', d.connection.hideSensitiveApps),
      notificationRules: {for (final k in rules.keys) k: ?rules.name(k, AlertRule.values)},
    ),
    alerts: AlertSettings(
      overlayEnabled: alerts.get('overlayEnabled', d.alerts.overlayEnabled),
      overlayPosition: alerts.name('overlayPosition', OverlayPosition.values) ?? d.alerts.overlayPosition,
      overlayTimeout: Duration(milliseconds: alerts.get('overlayTimeoutMs', d.alerts.overlayTimeout.inMilliseconds)),
      focusModeBehavior: alerts.name('focusModeBehavior', FocusBehavior.values) ?? d.alerts.focusModeBehavior,
      callOverlayEnabled: alerts.get('callOverlayEnabled', d.alerts.callOverlayEnabled),
      genericSystemToast: alerts.get('genericSystemToast', d.alerts.genericSystemToast),
      otpActions: alerts.get('otpActions', d.alerts.otpActions),
    ),
    clipboard: ClipboardSettings(syncEnabled: r.section('clipboard').get('syncEnabled', d.clipboard.syncEnabled)),
    files: FileSettings(
      incomingFolder: files.get('incomingFolder', d.files.incomingFolder),
      confirmDelete: files.get('confirmDelete', d.files.confirmDelete),
    ),
    mirror: MirrorSettings(
      keepAwake: mirror.get('keepAwake', d.mirror.keepAwake),
      engine: mirror.name('engine', MirrorEngine.values) ?? d.mirror.engine,
      options: MirrorOptions(
        maxSize: options.maybe<int>('maxSize'),
        bitrate: options.maybe<int>('bitrate'),
        maxFps: options.maybe<int>('maxFps'),
        rotation: options.name('rotation', MirrorRotation.values),
        screenOff: options.maybe<bool>('screenOff'),
        stayAwake: options.maybe<bool>('stayAwake'),
        showTouches: options.maybe<bool>('showTouches'),
        engine: options.name('engine', MirrorEngine.values) ?? d.mirror.options.engine,
      ),
    ),
    shell: ShellSettings(
      startMinimized: shell.get('startMinimized', d.shell.startMinimized),
      startOnLogin: shell.get('startOnLogin', d.shell.startOnLogin),
      closeToTray: shell.get('closeToTray', d.shell.closeToTray),
      mediaControls: shell.get('mediaControls', d.shell.mediaControls),
      jumpList: shell.get('jumpList', d.shell.jumpList),
      taskbarBadge: shell.get('taskbarBadge', d.shell.taskbarBadge),
      hotkeys: [
        for (final h in shell.list('hotkeys'))
          if (h.maybe<String>('actionId') case final id?)
            if (h.maybe<String>('chord') case final chord?) HotkeyBinding(actionId: id, chord: chord, enabled: h.get('enabled', true)),
      ],
    ),
    appearance: AppearanceSettings(
      look: look.name('look', AppLook.values) ?? d.appearance.look,
      themeId: look.maybe<String>('themeId'),
      reduceMotion: look.get('reduceMotion', d.appearance.reduceMotion),
      compact: look.get('compact', d.appearance.compact),
      colorMode: look.name('colorMode', ColorMode.values) ?? d.appearance.colorMode,
      glassTint: look.get<num>('glassTint', d.appearance.glassTint).toDouble().clamp(0.0, 1.0),
    ),
    advanced: AdvancedSettings(
      vaultLockEnabled: advanced.get('vaultLockEnabled', d.advanced.vaultLockEnabled),
      bleProximityLock: advanced.get('bleProximityLock', d.advanced.bleProximityLock),
      proximityGraceSeconds: advanced.get('proximityGraceSeconds', d.advanced.proximityGraceSeconds),
    ),
  );
}

class _Reader {
  _Reader(Object? json) : _map = json is Map<String, Object?> ? json : const {};

  final Map<String, Object?> _map;

  Iterable<String> get keys => _map.keys;

  _Reader section(String key) => _Reader(_map[key]);

  List<_Reader> list(String key) => switch (_map[key]) {
        final List<Object?> l => [for (final e in l) _Reader(e)],
        _ => const [],
      };

  T? maybe<T extends Object>(String key) {
    final v = _map[key];
    return v is T ? v : null;
  }

  T get<T extends Object>(String key, T fallback) => maybe<T>(key) ?? fallback;

  T? name<T extends Enum>(String key, List<T> values) => values.asNameMap()[_map[key]];
}
