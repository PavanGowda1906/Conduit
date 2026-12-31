// Home page. Placeholder from B1; B2: connection hero, telemetry, quick actions, Now Playing, Send to phone.

import 'package:flutter/widgets.dart';

import '../../shell/page.dart';

class HomePage extends StatelessWidget {
  const HomePage({super.key});

  @override
  Widget build(BuildContext context) => const ConduitPage(title: 'Home', children: [LoadingState(label: 'Coming soon')]);
}
