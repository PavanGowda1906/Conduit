import 'package:conduit_windows/app/host_os.dart';
import 'package:conduit_windows/scrcpy/scrcpy_config.dart';
import 'package:conduit_windows/scrcpy/scrcpy_locator.dart';
import 'package:flutter_test/flutter_test.dart';

void main() {
  group('HostOs', () {
    test('names the file manager per OS', () {
      expect(HostOs.fileManagerNameFor('windows'), 'Explorer');
      expect(HostOs.fileManagerNameFor('macos'), 'Finder');
      expect(HostOs.fileManagerNameFor('linux'), 'Files');
      expect(HostOs.revealLabelFor('windows'), 'Show in Explorer');
      expect(HostOs.revealLabelFor('macos'), 'Reveal in Finder');
      expect(HostOs.revealLabelFor('linux'), 'Show in Files');
    });

    test('parses user-dirs.dirs', () {
      const text = '# written by xdg-user-dirs-update\n'
          'XDG_DESKTOP_DIR="\$HOME/Desktop"\n'
          'XDG_DOWNLOAD_DIR="\$HOME/Downloads/"\n'
          'XDG_VIDEOS_DIR="/data/Video"\n'
          'XDG_TEMPLATES_DIR="\$HOME/"\n'
          'XDG_MUSIC_DIR="relative/Music"\n'
          'XDG_PICTURES_DIR="\$HOME/../etc"\n';
      final dirs = HostOs.parseUserDirs(text, '/home/me');
      expect(dirs['DESKTOP'], '/home/me/Desktop');
      expect(dirs['DOWNLOAD'], '/home/me/Downloads');
      expect(dirs['VIDEOS'], '/data/Video');
      expect(dirs.containsKey('TEMPLATES'), isFalse, reason: r'"$HOME/" means the folder is disabled');
      expect(dirs.containsKey('MUSIC'), isFalse, reason: 'relative paths are not allowed');
      expect(dirs.containsKey('PICTURES'), isFalse, reason: 'no parent-directory escapes');
    });

    test('quotes D-Bus string arguments so a file name cannot break out', () {
      expect(HostOs.gvariantString('file:///home/me/a.png'), "'file:///home/me/a.png'");
      expect(HostOs.gvariantString("it's"), r"'it\'s'");
      expect(HostOs.gvariantString(r"a\'], 'x"), r"'a\\\'], \'x'");
    });
  });

  group('Linux scrcpy', () {
    test('renders with OpenGL on Linux', () {
      expect(ScrcpyRenderDriver.forOs('linux'), ScrcpyRenderDriver.opengl);
      expect(ScrcpyRenderDriver.forOs('windows'), ScrcpyRenderDriver.direct3d);
      expect(ScrcpyRenderDriver.forOs('macos'), ScrcpyRenderDriver.metal);
    });

    test('runs scrcpy as an X11 client when an X display exists', () {
      final env = ScrcpyLocator.environment(parent: const {'DISPLAY': ':0', 'PATH': '/usr/bin'}, windows: false, linux: true);
      expect(env['SDL_VIDEODRIVER'], 'x11');
      expect(env['SDL_VIDEO_DRIVER'], 'x11');
      // No X display (pure Wayland without XWayland): leave SDL alone.
      final wayland = ScrcpyLocator.environment(parent: const {'WAYLAND_DISPLAY': 'wayland-0'}, windows: false, linux: true);
      expect(wayland.containsKey('SDL_VIDEODRIVER'), isFalse);
      // The user's own choice wins.
      final mine = ScrcpyLocator.environment(parent: const {'DISPLAY': ':0', 'SDL_VIDEODRIVER': 'wayland'}, windows: false, linux: true);
      expect(mine['SDL_VIDEODRIVER'], 'wayland');
      expect(mine.containsKey('SDL_VIDEO_DRIVER'), isFalse);
      // Never on macOS.
      final mac = ScrcpyLocator.environment(parent: const {'DISPLAY': ':0'}, windows: false, linux: false);
      expect(mac.containsKey('SDL_VIDEODRIVER'), isFalse);
    });
  });
}
