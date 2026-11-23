import 'package:flutter/material.dart';

import 'app_dropdown.dart';
import 'bridge.dart';
import 'form_field_layout.dart';

class ChannelSchedule extends StatefulWidget {
  const ChannelSchedule({super.key, required this.bridge, required this.task});

  final ChatBridge bridge;
  final Map task;

  @override
  State<ChannelSchedule> createState() => _ChannelScheduleState();
}

class _ChannelScheduleState extends State<ChannelSchedule> {
  Map? view;
  String? session, error;
  bool busy = true;

  Future<dynamic> call(
    String action, [
    Map<String, dynamic> fields = const {},
  ]) => widget.bridge.call({
    'command': 'channelSettings',
    'request': {'action': action, 'task': widget.task['id'], ...fields},
  });

  @override
  void initState() {
    super.initState();
    load();
  }

  Future<void> load() async {
    try {
      final result = await call('scheduledDestinations') as Map;
      if (mounted) {
        setState(() {
          view = result;
          session =
              ((result['route'] as Map)['target'] as Map?)?['session']
                  as String?;
        });
      }
    } catch (e) {
      if (mounted) setState(() => error = e.toString());
    } finally {
      if (mounted) setState(() => busy = false);
    }
  }

  Future<void> save() async {
    setState(() {
      busy = true;
      error = null;
    });
    try {
      final target =
          (view!['items'] as List)
                  .where((item) => item['session'] == session)
                  .firstOrNull
              as Map?;
      await call('scheduledDestination', {
        'taskRevision': widget.task['revision'],
        'revision': (view!['route'] as Map)['revision'],
        'session': session,
        'bindingRevision': target?['revision'],
      });
      if (mounted) Navigator.pop(context);
    } catch (e) {
      if (mounted) setState(() => error = e.toString());
    } finally {
      if (mounted) setState(() => busy = false);
    }
  }

  @override
  Widget build(BuildContext context) {
    final targets = (view?['items'] as List? ?? []).cast<Map>();
    final stale =
        session != null &&
        !targets.any((target) => target['session'] == session);
    return AlertDialog(
      title: const Text('Result delivery'),
      content: SizedBox(
        width: 420,
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            if (view == null && busy) const LinearProgressIndicator(),
            if (view != null) ...[
              FieldLabel(
                label: 'Destination',
                child: AppDropdown<String>(
                  initialValue: session ?? '',
                  onChanged: busy
                      ? null
                      : (selected) => setState(
                          () => session = selected == '' ? null : selected,
                        ),
                  items: [
                    const DropdownMenuItem(
                      value: '',
                      child: Text('Dolores only'),
                    ),
                    if (stale)
                      DropdownMenuItem(
                        value: session,
                        enabled: false,
                        child: const Text('Previous destination unavailable'),
                      ),
                    for (final target in targets)
                      DropdownMenuItem(
                        value: target['session'] as String,
                        child: Text(
                          '${target['principal']}',
                          overflow: TextOverflow.ellipsis,
                        ),
                      ),
                  ],
                ),
              ),
              const SizedBox(height: 12),
              const Text(
                'Selecting a channel sends the saved result text in the allowed hours from Companionship settings. Review what this task may share.',
              ),
            ],
            if (error case final String message)
              Text(
                message,
                style: TextStyle(color: Theme.of(context).colorScheme.error),
              ),
          ],
        ),
      ),
      actions: [
        TextButton(
          onPressed: busy ? null : () => Navigator.pop(context),
          child: const Text('Cancel'),
        ),
        FilledButton(
          onPressed: busy || view == null || stale ? null : save,
          child: const Text('Save destination'),
        ),
      ],
    );
  }
}
