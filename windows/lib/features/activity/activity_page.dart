// Activity page. Placeholder from B1; B8: transfers, problems and recent actions.

import 'package:flutter/widgets.dart';

import '../../shell/page.dart';

class ActivityPage extends StatelessWidget {
  const ActivityPage({super.key});

  @override
  Widget build(BuildContext context) => const ConduitPage(title: 'Activity', children: [LoadingState(label: 'Coming soon')]);
}
