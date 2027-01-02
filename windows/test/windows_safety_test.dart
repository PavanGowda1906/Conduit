import 'package:conduit_windows/app/incoming_controller.dart' show isRiskyToOpen;
import 'package:conduit_windows/app/windows_safety.dart';
import 'package:flutter_test/flutter_test.dart';

void main() {
  group('windowsSafeFileName', () {
    test('keeps ordinary names', () {
      expect(windowsSafeFileName('Holiday photo.jpg'), 'Holiday photo.jpg');
      expect(windowsSafeFileName('report-v2.final.pdf'), 'report-v2.final.pdf');
    });

    test('drops trailing dots and spaces, which Windows strips and which change the extension', () {
      expect(windowsSafeFileName('invoice.pdf.exe.'), 'invoice.pdf.exe');
      expect(windowsSafeFileName('setup.exe . . '), 'setup.exe');
      expect(windowsSafeFileName('notes.txt   '), 'notes.txt');
    });

    test('removes alternate data stream and other forbidden characters', () {
      expect(windowsSafeFileName(r'run.exe::$DATA'), r'run.exe$DATA');
      expect(windowsSafeFileName('a<b>c:"d|e?f*.txt'), 'abcdef.txt');
      expect(windowsSafeFileName('photo\u202Egpj.exe'), 'photogpj.exe');
      expect(windowsSafeFileName('tab\there.txt'), 'tabhere.txt');
    });

    test('keeps the last path segment only', () {
      expect(windowsSafeFileName(r'..\..\Windows\System32\evil.dll'), 'evil.dll');
      expect(windowsSafeFileName('../../.ssh/authorized_keys'), 'authorized_keys');
      expect(windowsSafeFileName(r'C:\Users\x\Desktop\a.png'), 'a.png');
      expect(windowsSafeFileName(r'\\server\share\b.png'), 'b.png');
    });

    test('renames reserved device names, with or without an extension, in any case', () {
      expect(windowsSafeFileName('CON'), '_CON');
      expect(windowsSafeFileName('nul.txt'), '_nul.txt');
      expect(windowsSafeFileName('Com1.tar.gz'), '_Com1.tar.gz');
      expect(windowsSafeFileName('lpt9'), '_lpt9');
      expect(windowsSafeFileName('console.txt'), 'console.txt');
    });

    test('hidden, empty and dot-only names fall back', () {
      expect(windowsSafeFileName('.bashrc'), 'bashrc');
      expect(windowsSafeFileName(''), 'Shared File');
      expect(windowsSafeFileName('..'), 'Shared File');
      expect(windowsSafeFileName(' . . '), 'Shared File');
      expect(windowsSafeFileName('???', fallback: 'File 1'), 'File 1');
    });

    test('caps the length and keeps a short extension', () {
      final long = '${'a' * 300}.jpg';
      final safe = windowsSafeFileName(long);
      expect(safe.length, 180);
      expect(safe.endsWith('.jpg'), isTrue);
    });
  });

  group('isSafeToOpen', () {
    test('allows viewer types', () {
      for (final n in ['a.jpg', 'b.PNG', 'c.mp4', 'd.pdf', 'e.txt', 'f.docx']) {
        expect(isSafeToOpen(n), isTrue, reason: n);
      }
    });

    test('refuses executables, scripts, shortcuts, archives, images and macro documents', () {
      for (final n in [
        'a.exe', 'a.msi', 'a.bat', 'a.cmd', 'a.ps1', 'a.vbs', 'a.vbe', 'a.js', 'a.jse', 'a.wsf', 'a.hta', 'a.scr', //
        'a.lnk', 'a.url', 'a.scf', 'a.appref-ms', 'a.settingcontent-ms', 'a.library-ms', 'a.search-ms', 'a.chm',
        'a.iso', 'a.img', 'a.vhd', 'a.vhdx', 'a.zip', 'a.dll', 'a.xll', 'a.docm', 'a.xlsm', 'a.msix', 'a.appinstaller',
        'a.apk', 'a.reg', 'a.cpl', 'a.diagcab', 'a.mht', 'noextension',
      ]) {
        expect(isSafeToOpen(n), isFalse, reason: n);
      }
    });

    test('decides on the name Windows will use, not the raw one', () {
      expect(isSafeToOpen('invoice.pdf.exe.'), isFalse);
      expect(isSafeToOpen(r'run.exe::$DATA'), isFalse);
      expect(isSafeToOpen('photo.jpg.'), isTrue);
      expect(isRiskyToOpen('invoice.pdf.exe.'), isTrue);
    });
  });

  group('systemTool', () {
    test('uses the absolute system folder, never a bare name', () {
      expect(systemTool('explorer.exe', environment: {'SystemRoot': r'C:\Windows'}), r'C:\Windows\explorer.exe');
      expect(systemTool('taskkill.exe', environment: {'SystemRoot': r'D:\WINDOWS\'}), r'D:\WINDOWS\System32\taskkill.exe');
    });

    test('ignores a missing or relative SystemRoot', () {
      expect(systemTool('explorer.exe', environment: {}), r'C:\Windows\explorer.exe');
      expect(systemTool('explorer.exe', environment: {'SystemRoot': r'.\fake'}), r'C:\Windows\explorer.exe');
    });
  });
}
