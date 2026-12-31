// Files page. Placeholder from B1; B5: browse /sdcard, transfers, search.

import 'package:flutter/widgets.dart';

import '../../shell/page.dart';

class FilesPage extends StatelessWidget {
  const FilesPage({super.key});

  @override
  Widget build(BuildContext context) => const ConduitPage(title: 'Files', children: [LoadingState(label: 'Coming soon')]);
}
