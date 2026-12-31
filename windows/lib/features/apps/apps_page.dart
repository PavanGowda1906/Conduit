// Apps page. Placeholder from B1; B5: installed apps, launch, stop, install APK.

import 'package:flutter/widgets.dart';

import '../../shell/page.dart';

class AppsPage extends StatelessWidget {
  const AppsPage({super.key});

  @override
  Widget build(BuildContext context) => const ConduitPage(title: 'Apps', children: [LoadingState(label: 'Coming soon')]);
}
