// Windows-safe handling of names and tools that come from outside the app (docs/SECURITY-WINDOWS.md).
//
// The phone chooses the names of the files it shares. Windows silently drops trailing dots and spaces,
// treats `name:stream` as an alternate data stream and reserves CON/NUL/COM1/... in every folder, so a
// name that looks harmless ("invoice.pdf.exe.") can land on disk as something that runs. Every PC-side
// save path goes through [windowsSafeFileName]; "Open" is offered only for [isSafeToOpen] types.

import 'dart:io';

const _reservedBaseNames = {
  'con', 'prn', 'aux', 'nul', 'conin\$', 'conout\$', //
  'com0', 'com1', 'com2', 'com3', 'com4', 'com5', 'com6', 'com7', 'com8', 'com9', 'com¹', 'com²', 'com³',
  'lpt0', 'lpt1', 'lpt2', 'lpt3', 'lpt4', 'lpt5', 'lpt6', 'lpt7', 'lpt8', 'lpt9', 'lpt¹', 'lpt²', 'lpt³',
};

const _maxNameLength = 180;

bool _forbidden(int r) => r < 0x20 || r == 0x7F || (r >= 0x80 && r <= 0x9F) || '<>:"/\\|?*'.codeUnits.contains(r) || r == 0x202E;

String _trimEnds(String s) {
  var t = s;
  // Leading dots hide files; trailing dots and spaces are dropped by Windows (and change the extension).
  while (t.isNotEmpty && (t.startsWith('.') || t.startsWith(' '))) {
    t = t.substring(1);
  }
  while (t.isNotEmpty && (t.endsWith('.') || t.endsWith(' '))) {
    t = t.substring(0, t.length - 1);
  }
  return t;
}

/// One safe path component for a file saved on this PC: the last path segment only, no characters Windows
/// forbids or reinterprets (including `:` streams and the right-to-left override), no leading dots, no
/// trailing dots or spaces, no reserved device names, at most 180 UTF-16 units. Never empty.
String windowsSafeFileName(String raw, {String fallback = 'Shared File'}) {
  final segment = raw.replaceAll('\\', '/').split('/').where((s) => s.isNotEmpty).lastOrNull ?? '';
  var name = _trimEnds(String.fromCharCodes(segment.runes.where((r) => !_forbidden(r))));
  if (name.isEmpty) return fallback;
  final dot = name.indexOf('.');
  final base = (dot < 0 ? name : name.substring(0, dot)).trimRight().toLowerCase();
  if (_reservedBaseNames.contains(base)) name = '_$name';
  if (name.length > _maxNameLength) {
    final last = name.lastIndexOf('.');
    final ext = last > 0 && name.length - last <= 16 ? name.substring(last) : '';
    name = _trimEnds(name.substring(0, _maxNameLength - ext.length)) + ext;
  }
  return name.isEmpty ? fallback : name;
}

/// The extension of an already sanitized name, lower case, without the dot ("" when there is none).
String extensionOf(String safeName) {
  final dot = safeName.lastIndexOf('.');
  return dot <= 0 ? '' : safeName.substring(dot + 1).toLowerCase();
}

/// Types that open in a viewer and cannot run code or carry macros. Everything else (executables, scripts,
/// shortcuts, installers, disk images, archives, macro documents, help files, unknown types) can only be
/// revealed in Explorer, where SmartScreen and Mark-of-the-Web apply.
const safeToOpenExtensions = {
  'jpg', 'jpeg', 'png', 'gif', 'webp', 'heic', 'heif', 'bmp', 'avif', //
  'mp4', 'mov', 'mkv', 'webm', 'm4v', '3gp',
  'mp3', 'm4a', 'aac', 'wav', 'ogg', 'opus', 'flac',
  'pdf', 'txt', 'csv', 'docx', 'xlsx', 'pptx', 'odt', 'ods', 'odp',
};

/// Whether the UI may offer "Open" for a file the phone sent. Sanitizes first, so the decision is made on
/// the name Windows will actually use.
bool isSafeToOpen(String name) => safeToOpenExtensions.contains(extensionOf(windowsSafeFileName(name)));

/// Full path of a Windows tool in the system folder. Never start one by bare name: CreateProcess searches
/// the app folder and the current folder first, so a planted `explorer.exe` next to a portable copy would run.
String systemTool(String exe, {Map<String, String>? environment}) {
  final env = environment ?? Platform.environment;
  var root = env['SystemRoot'] ?? env['SYSTEMROOT'] ?? env['windir'] ?? '';
  if (root.isEmpty || !RegExp(r'^[A-Za-z]:\\').hasMatch(root)) root = r'C:\Windows';
  if (root.endsWith('\\')) root = root.substring(0, root.length - 1);
  return exe.toLowerCase() == 'explorer.exe' ? '$root\\$exe' : '$root\\System32\\$exe';
}

/// `C:\Windows\explorer.exe`.
String get explorerExe => systemTool('explorer.exe');
