// Settings > Files: the phone folder that files sent from this PC land in (checked to sit inside /sdcard; the
// core jails it again) and whether deleting on the phone asks first.

import 'package:flutter/widgets.dart' hide ClipboardStatus;

import '../../../bridge/conduit_api.dart';
import '../../../core/conduit_env.dart';
import '../../../theme/pixel_theme.dart';
import '../../../theme/typography.dart';
import '../../../ui/pixel/buttons.dart';
import '../../files/files_common.dart';
import '../settings_widgets.dart';

class FilesSettingsSection extends StatefulWidget {
  const FilesSettingsSection({super.key});

  @override
  State<FilesSettingsSection> createState() => _FilesSettingsSectionState();
}

class _FilesSettingsSectionState extends State<FilesSettingsSection> {
  late final ConduitEnv _env = context.envRead;
  late final _folder = TextEditingController(text: _env.currentSettings.files.incomingFolder);

  @override
  void dispose() {
    _folder.dispose();
    super.dispose();
  }

  Future<void> _save() async {
    final v = normalizePhonePath(_folder.text.trim());
    if (incomingFolderProblem(_folder.text) != null) return;
    if (await _env.messages.run(
      () => _env.updateSettings(SettingsPatch(files: FileSettingsPatch(incomingFolder: v))),
      done: 'Incoming folder saved',
    )) {
      _folder.text = v;
    }
  }

  @override
  Widget build(BuildContext context) {
    final p = context.palette;
    return ListenableBuilder(
      listenable: Listenable.merge([_env.settings, _folder]),
      builder: (context, _) {
        final f = _env.currentSettings.files;
        final problem = _folder.text.isEmpty ? null : incomingFolderProblem(_folder.text);
        final changed = normalizePhonePath(_folder.text.trim()) != f.incomingFolder;
        return SettingsGroup(
          title: 'Files',
          rows: [
            Column(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: [
                Text('Incoming folder', style: PixelType.labelLarge.copyWith(color: p.onSurface)),
                const SizedBox(height: 2),
                Text('Where files sent from this PC land on the phone. It must be inside /sdcard.', style: PixelType.labelMedium.copyWith(color: p.onSurfaceVariant)),
                const SizedBox(height: 10),
                Row(
                  children: [
                    Expanded(
                      child: PillTextField(controller: _folder, hint: '/sdcard/Download/Conduit', icon: 'folder', color: p.surfaceContainerLow, onSubmitted: (_) => _save()),
                    ),
                    const SizedBox(width: 8),
                    PixelPillButton('Save', role: PillRole.primary, enabled: changed && incomingFolderProblem(_folder.text) == null, onPressed: _save),
                  ],
                ),
                if (problem != null) ...[
                  const SizedBox(height: 6),
                  Semantics(
                    liveRegion: true,
                    child: Text(problem, style: PixelType.labelMedium.copyWith(color: p.error)),
                  ),
                ],
              ],
            ),
            SettingsSwitchRow(
              title: 'Ask before deleting',
              subtitle: 'Confirm before a file or folder is deleted on the phone. Deleting cannot be undone.',
              value: f.confirmDelete,
              onChanged: (v) => patchSettings(context, SettingsPatch(files: FileSettingsPatch(confirmDelete: v))),
            ),
          ],
        );
      },
    );
  }
}
