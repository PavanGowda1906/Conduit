// Port of macos/Tests/ConduitHelpersTests/ThemeEngineTests.swift (parser + mapping parts).
import 'dart:convert';

import 'package:conduit_windows/theme/palette.dart';
import 'package:conduit_windows/theme/terminal_themes.dart';
import 'package:conduit_windows/theme/theme_parser.dart';
import 'package:flutter_test/flutter_test.dart';

String hx(Rgb c) => hexOf(c.color);
ParsedTheme parse(String text, [String name = 'Test']) => TerminalThemeParser.parse(utf8.encode(text), name);
String two(int v) => v.toRadixString(16).padLeft(2, '0');

void main() {
  test('hex forms', () {
    expect(hx(parseColor('#1e1e2e')!), '#1E1E2E');
    expect(hx(parseColor('1E1E2E')!), '#1E1E2E');
    expect(hx(parseColor('0x1d1f21')!), '#1D1F21');
    expect(hx(parseColor("'#abc'")!), '#AABBCC');
    expect(hx(parseColor('#11223344')!), '#112233');
    expect(hx(parseColor('rgb:ff/80/00')!), '#FF8000');
    expect(parseColor('base00'), isNull);
    expect(parseColor('#12345'), isNull);
    expect(parseColor('none'), isNull);
  });

  test('Ghostty', () {
    var text = 'background = 1e1e2e\nforeground = #cdd6f4\ncursor-color = #f5e0dc\nselection-background = #585b70\n';
    for (var i = 0; i < 16; i++) {
      text += 'palette = $i=#${two(i)}0000\n';
    }
    final r = parse(text, 'Catppuccin Mocha');
    expect(r.format, TerminalThemeFormat.ghostty);
    expect(r.theme.name, 'Catppuccin Mocha');
    expect(hx(r.theme.background), '#1E1E2E');
    expect(hx(r.theme.ansi[15]), '#0F0000');
    expect(r.theme.isDark, isTrue);
  });

  test('kitty', () {
    var text = '# vim:ft=kitty\nbackground #fbf1c7\nforeground   #3c3836\ncursor #3c3836  # comment\nselection_background #ebdbb2\n';
    for (var i = 0; i < 16; i++) {
      text += 'color$i #${two(i * 10)}1010\n';
    }
    final r = parse(text);
    expect(r.format, TerminalThemeFormat.kitty);
    expect(hx(r.theme.background), '#FBF1C7');
    expect(hx(r.theme.ansi[3]), '#1E1010');
    expect(r.theme.isDark, isFalse);
  });

  test('Alacritty TOML', () {
    const text = '''
[colors.primary]
background = '#1d1f21' # dark
foreground = "#c5c8c6"

[colors.cursor]
cursor = "#ffffff"

[colors.selection]
background = "#373b41"

[colors.normal]
black = "#1d1f21"
red = "#cc6666"
green = "#b5bd68"
yellow = "#f0c674"
blue = "#81a2be"
magenta = "#b294bb"
cyan = "#8abeb7"
white = "#c5c8c6"

[colors.bright]
black = "#666666"
red = "#d54e53"
green = "#b9ca4a"
yellow = "#e7c547"
blue = "#7aa6da"
magenta = "#c397d8"
cyan = "#70c0b1"
white = "#eaeaea"
''';
    final r = parse(text);
    expect(r.format, TerminalThemeFormat.alacritty);
    expect(hx(r.theme.background), '#1D1F21');
    expect(hx(r.theme.ansi[4]), '#81A2BE');
    expect(hx(r.theme.ansi[12]), '#7AA6DA');
  });

  test('Alacritty YAML and dotted TOML', () {
    const yaml = '''
colors:
  primary:
    background: '0x002b36'
    foreground: '0x839496'
  normal:
    black:   '0x073642'
    red:     '0xdc322f'
    green:   '0x859900'
    yellow:  '0xb58900'
    blue:    '0x268bd2'
    magenta: '0xd33682'
    cyan:    '0x2aa198'
    white:   '0xeee8d5'
''';
    final y = parse(yaml);
    expect(hx(y.theme.background), '#002B36');
    expect(hx(y.theme.ansi[1]), '#DC322F');
    expect(hx(y.theme.ansi[9]), '#DC322F');
    final d = parse('colors.primary.background = "#101010"\ncolors.primary.foreground = "#efefef"\n');
    expect(hx(d.theme.background), '#101010');
    expect(hx(d.theme.foreground), '#EFEFEF');
  });

  test('pywal JSON', () {
    final colors = {for (var i = 0; i < 16; i++) 'color$i': '#${two(i)}${two(i * 2)}${two(i * 3)}'};
    final json = jsonEncode({
      'wallpaper': '/home/me/wall.png',
      'special': {'background': '#0b0d10', 'foreground': '#c4c6c8', 'cursor': '#c4c6c8'},
      'colors': colors,
    });
    final r = parse(json, 'pywal');
    expect(r.format, TerminalThemeFormat.pywal);
    expect(hx(r.theme.background), '#0B0D10');
    expect(hx(r.theme.ansi[5]), '#050A0F');
  });

  test('base16 YAML', () {
    const text = '''
scheme: "Gruvbox dark, medium"
author: "Dawid Kurek"
base00: "282828"
base01: "3c3836"
base02: "504945"
base03: "665c54"
base04: "bdae93"
base05: "d5c4a1"
base06: "ebdbb2"
base07: "fbf1c7"
base08: "fb4934"
base09: "fe8019"
base0A: "fabd2f"
base0B: "b8bb26"
base0C: "8ec07c"
base0D: "83a598"
base0E: "d3869b"
base0F: "d65d0e"
''';
    final r = parse(text);
    expect(r.format, TerminalThemeFormat.base16);
    expect(r.theme.name, 'Gruvbox dark, medium');
    expect(hx(r.theme.background), '#282828');
    expect(hx(r.theme.foreground), '#D5C4A1');
    expect(hx(r.theme.ansi[4]), '#83A598');
    expect(hx(r.theme.ansi[1]), '#FB4934');
    expect(hx(r.theme.ansi[8]), '#665C54');
    final t = parse('system: "base16"\nname: "Nested"\npalette:\n  base00: "#111111"\n  base05: "#eeeeee"\n  base0D: "#3366ff"\n');
    expect(t.theme.name, 'Nested');
    expect(hx(t.theme.ansi[4]), '#3366FF');
  });

  test('Xresources with defines', () {
    const text = '''
! pywal
#define base00 #1a1b26
*.background: base00
*.foreground: #c0caf5
URxvt*cursorColor: #c0caf5
*color0:  #15161e
*.color1: rgb:f7/76/8e
*color2:  #9ece6a
*color3:  #e0af68
*color4:  #7aa2f7
*color5:  #bb9af7
*color6:  #7dcfff
*color7:  #a9b1d6
''';
    final r = parse(text);
    expect(r.format, TerminalThemeFormat.xresources);
    expect(hx(r.theme.background), '#1A1B26');
    expect(hx(r.theme.ansi[1]), '#F7768E');
  });

  test('Windows Terminal and iTerm2', () {
    final wt = jsonEncode({
      'name': 'One Half Dark', 'background': '#282C34', 'foreground': '#DCDFE4', 'cursorColor': '#A3B3CC',
      'black': '#282C34', 'red': '#E06C75', 'green': '#98C379', 'yellow': '#E5C07B',
      'blue': '#61AFEF', 'purple': '#C678DD', 'cyan': '#56B6C2', 'white': '#DCDFE4',
    });
    final r = parse(wt, 'x');
    expect(r.format, TerminalThemeFormat.windowsTerminal);
    expect(r.theme.name, 'One Half Dark');
    expect(hx(r.theme.ansi[5]), '#C678DD');

    String comp(double r, double g, double b) =>
        '<dict><key>Blue Component</key><real>$b</real><key>Color Space</key><string>sRGB</string><key>Green Component</key><real>$g</real><key>Red Component</key><real>$r</real></dict>';
    final sb = StringBuffer('<?xml version="1.0" encoding="UTF-8"?>\n<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">\n<plist version="1.0">\n<dict>\n');
    for (var i = 0; i < 16; i++) {
      sb.write('<key>Ansi $i Color</key>${comp(i / 15, 0, 0)}\n');
    }
    sb.write('<key>Background Color</key>${comp(0, 0, 0)}\n<key>Foreground Color</key>${comp(1, 1, 1)}\n</dict>\n</plist>\n');
    final it = parse(sb.toString(), 'Imported');
    expect(it.format, TerminalThemeFormat.iterm);
    expect(it.theme.name, 'Imported');
    expect(hx(it.theme.ansi[15]), '#FF0000');
  });

  test('rejects files without colors', () {
    expect(() => parse(''), throwsA(isA<ThemeParseException>()));
    expect(() => parse('font-size = 13\nwindow-padding-x = 4\n'), throwsA(isA<ThemeParseException>()));
    expect(() => TerminalThemeParser.parse(List.filled(TerminalThemeParser.maxBytes + 1, 32), 'big'),
        throwsA(predicate((e) => e is ThemeParseException && e.message.contains('too large'))));
    expect(parse('background = #000000\nforeground = #ffffff\n').theme.ansi.length, 16);
  });

  test('every bundled theme round-trips and is readable', () async {
    TestWidgetsFlutterBinding.ensureInitialized();
    final themes = await BundledThemes.load();
    for (final t in themes) {
      var text = 'background = ${hx(t.background)}\nforeground = ${hx(t.foreground)}\n';
      for (var i = 0; i < 16; i++) {
        text += 'palette = $i=${hx(t.ansi[i])}\n';
      }
      final p = parse(text, t.name).theme;
      expect(hx(p.background), hx(t.background), reason: t.name);
      final roles = terminalPalette(p, ThemeAccent.auto);
      double con(c1, c2) => Rgb.of24(c1.toARGB32() & 0xFFFFFF).contrast(Rgb.of24(c2.toARGB32() & 0xFFFFFF));
      expect(con(roles.onSurface, roles.surface), greaterThanOrEqualTo(4.45), reason: t.name);
      expect(con(roles.onPrimaryContainer, roles.primaryContainer), greaterThanOrEqualTo(4.35), reason: t.name);
    }
  });
}
