// Boundary rule (Master Plan §9.2): UI code never imports generated Rust code. Only bridge/rust_bridge.dart,
// bridge/rust_conduit_api.dart and lib/src/rust/** may import lib/src/rust/**, package:rust_lib_conduit_windows
// or dart:ffi. Inherited files pending migration are listed in boundary_allowlist.txt, which may only shrink.

import 'dart:io';

import 'package:flutter_test/flutter_test.dart';

const _alwaysAllowed = {'bridge/rust_bridge.dart', 'bridge/rust_conduit_api.dart'};

/// Inherited lib/ui files that imported generated code when windows/ was brought back (4399823). The plan
/// keeps lib/ui/** off the allowlist; these predate the contract and leave it as B1-B5 migrate them. No file
/// may be added here.
const _inheritedUi = {
  'ui/dialogs/pair_dialog.dart',
  'ui/screens/alerts_screen.dart',
  'ui/screens/apps/app_card.dart',
  'ui/screens/apps_screen.dart',
  'ui/screens/files/files_sheets.dart',
  'ui/screens/files_screen.dart',
  'ui/screens/home_screen.dart',
  'ui/screens/settings_screen.dart',
  'ui/shell/nav_pill.dart',
};

final _directive = RegExp(r'''^\s*(?:import|export)\s+['"]([^'"]+)['"]''', multiLine: true);

/// Whether [uri], imported from lib/[from], reaches generated Rust code or dart:ffi.
bool reachesGenerated(String from, String uri) {
  if (uri == 'dart:ffi') return true;
  if (uri.startsWith('package:rust_lib_conduit_windows/')) return true;
  if (uri.startsWith('package:conduit_windows/')) return uri.substring('package:conduit_windows/'.length).startsWith('src/rust/');
  if (uri.contains(':')) return false;
  final parts = from.split('/')..removeLast();
  for (final seg in uri.split('/')) {
    if (seg == '..') {
      if (parts.isNotEmpty) parts.removeLast();
    } else if (seg != '.' && seg.isNotEmpty) {
      parts.add(seg);
    }
  }
  return parts.join('/').startsWith('src/rust/');
}

/// lib-relative paths of files under lib/ that import generated code, excluding the allowed bridge files.
Set<String> currentViolations(Directory lib) {
  final out = <String>{};
  for (final f in lib.listSync(recursive: true).whereType<File>()) {
    if (!f.path.endsWith('.dart')) continue;
    final rel = f.path.substring(lib.path.length + 1).replaceAll('\\', '/');
    if (rel.startsWith('src/rust/') || _alwaysAllowed.contains(rel)) continue;
    final src = f.readAsStringSync();
    if (_directive.allMatches(src).any((m) => reachesGenerated(rel, m.group(1)!))) out.add(rel);
  }
  return out;
}

List<String> readAllowlist(File f) => f.readAsLinesSync().map((l) => l.trim()).where((l) => l.isNotEmpty && !l.startsWith('#')).toList();

/// Problems with [allowlist] given [violations]; empty means the boundary holds.
List<String> boundaryProblems(Set<String> violations, List<String> allowlist) {
  final problems = <String>[];
  final allowed = allowlist.toSet();
  for (final v in violations.difference(allowed).toList()..sort()) {
    problems.add('lib/$v imports generated Rust code. Use ConduitApi (lib/bridge/conduit_api.dart) instead.');
  }
  for (final s in allowed.difference(violations).toList()..sort()) {
    problems.add('$s no longer imports generated code: remove it from test/bridge/boundary_allowlist.txt (the list only shrinks).');
  }
  for (final e in allowlist) {
    final banned = e.startsWith('design/') || RegExp(r'^bridge/fake_[^/]*\.dart$').hasMatch(e) || (e.startsWith('ui/') && !_inheritedUi.contains(e));
    if (banned) problems.add('$e may never be on the allowlist (lib/ui/**, lib/design/** and bridge/fake_*.dart stay off generated code).');
  }
  if (allowlist.length != allowed.length) problems.add('boundary_allowlist.txt has duplicate entries.');
  final sorted = [...allowlist]..sort();
  if (!_listEq(sorted, allowlist)) problems.add('boundary_allowlist.txt must be sorted.');
  return problems;
}

bool _listEq(List<String> a, List<String> b) => a.length == b.length && Iterable.generate(a.length).every((i) => a[i] == b[i]);

void main() {
  test('no UI file imports generated Rust code except the shrinking inherited allowlist', () {
    final problems = boundaryProblems(currentViolations(Directory('lib')), readAllowlist(File('test/bridge/boundary_allowlist.txt')));
    expect(problems, isEmpty, reason: problems.join('\n'));
  });

  test('the contract, the fake and the factory never import generated code', () {
    final v = currentViolations(Directory('lib'));
    for (final f in ['bridge/models.dart', 'bridge/conduit_api.dart', 'bridge/fake_conduit_api.dart', 'bridge/fake_scenarios.dart', 'bridge/conduit_api_factory.dart']) {
      expect(File('lib/$f').existsSync(), isTrue, reason: f);
      expect(v.contains(f), isFalse, reason: f);
    }
  });

  test('the contract files import no Flutter', () {
    for (final f in ['lib/bridge/models.dart', 'lib/bridge/conduit_api.dart']) {
      final uris = _directive.allMatches(File(f).readAsStringSync()).map((m) => m.group(1)!).toList();
      expect(uris.where((u) => u.startsWith('package:')), isEmpty, reason: '$f: $uris');
      expect(uris.where((u) => u.startsWith('dart:') && !const {'dart:async', 'dart:typed_data', 'dart:collection'}.contains(u)), isEmpty, reason: '$f: $uris');
    }
  });

  group('rule checks', () {
    test('import resolution', () {
      expect(reachesGenerated('app/env.dart', '../src/rust/api/pairing.dart'), isTrue);
      expect(reachesGenerated('main.dart', 'src/rust/frb_generated.dart'), isTrue);
      expect(reachesGenerated('ui/x.dart', 'package:conduit_windows/src/rust/api/types.dart'), isTrue);
      expect(reachesGenerated('ui/x.dart', 'package:rust_lib_conduit_windows/rust_lib_conduit_windows.dart'), isTrue);
      expect(reachesGenerated('ui/x.dart', 'dart:ffi'), isTrue);
      expect(reachesGenerated('ui/x.dart', '../bridge/conduit_api.dart'), isFalse);
      expect(reachesGenerated('ui/x.dart', 'package:flutter/widgets.dart'), isFalse);
      expect(reachesGenerated('ui/x.dart', '../src/rusty/thing.dart'), isFalse);
    });

    test('a new violation fails', () {
      expect(boundaryProblems({'app/a.dart', 'app/new.dart'}, ['app/a.dart']), [contains('lib/app/new.dart')]);
    });

    test('a stale entry fails', () {
      expect(boundaryProblems({}, ['app/a.dart']), [contains('app/a.dart no longer imports')]);
    });

    test('ui, design and fake entries are rejected; frozen inherited ui files are not', () {
      expect(boundaryProblems({'ui/new_screen.dart'}, ['ui/new_screen.dart']), [contains('may never be on the allowlist')]);
      expect(boundaryProblems({'design/tokens.dart'}, ['design/tokens.dart']), [contains('may never be on the allowlist')]);
      expect(boundaryProblems({'bridge/fake_conduit_api.dart'}, ['bridge/fake_conduit_api.dart']), [contains('may never be on the allowlist')]);
      expect(boundaryProblems({'ui/screens/home_screen.dart'}, ['ui/screens/home_screen.dart']), isEmpty);
    });

    test('the list must be sorted', () {
      expect(boundaryProblems({'a.dart', 'b.dart'}, ['b.dart', 'a.dart']), [contains('sorted')]);
    });
  });
}
