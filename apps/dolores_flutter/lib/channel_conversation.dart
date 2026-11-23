import 'package:flutter/material.dart';

import 'bridge.dart';
import 'form_field_layout.dart';

Future<dynamic> channelConversationView(ChatBridge bridge, String session) =>
    bridge.call({
      'command': 'channelSettings',
      'request': {'action': 'conversation', 'session': session},
    });

class ChannelConversation extends StatefulWidget {
  const ChannelConversation({
    super.key,
    required this.bridge,
    required this.session,
    required this.initial,
  });

  final ChatBridge bridge;
  final String session;
  final Map initial;

  @override
  State<ChannelConversation> createState() => _ChannelConversationState();
}

class _ChannelConversationState extends State<ChannelConversation> {
  late Map details = widget.initial;
  String? error;
  bool busy = false;

  Future<void> perform([
    String? action,
    Map<String, dynamic> fields = const {},
  ]) async {
    if (busy) return;
    setState(() {
      busy = true;
      error = null;
    });
    try {
      if (action != null) {
        await widget.bridge.call({
          'command': 'channelSettings',
          'request': {'action': action, ...fields},
        });
      }
      final result = await channelConversationView(
        widget.bridge,
        widget.session,
      );
      if (mounted && result is Map) setState(() => details = result);
    } catch (e) {
      if (mounted) setState(() => error = e.toString());
    } finally {
      if (mounted) setState(() => busy = false);
    }
  }

  Future<void> link(Map binding, bool enable) async {
    if (enable) {
      final approved = await showDialog<bool>(
        context: context,
        builder: (context) => AlertDialog(
          title: const Text('Share desktop memory'),
          content: Text(
            'Allow the private channel principal ${binding['principal']} to learn and recall from the same memory as your desktop chats.',
          ),
          actions: [
            TextButton(
              onPressed: () => Navigator.pop(context, false),
              child: const Text('Cancel'),
            ),
            FilledButton(
              onPressed: () => Navigator.pop(context, true),
              child: const Text('Share memory'),
            ),
          ],
        ),
      );
      if (approved != true || !mounted) return;
    }
    await perform('shareMemory', {
      'binding': binding['id'],
      'revision': binding['revision'],
      'enabled': enable,
    });
  }

  @override
  Widget build(BuildContext context) {
    final binding = details['binding'] as Map;
    final private = binding['audience'] == 'private';
    final shared = (binding['memoryScope'] as Map)['id'] == 'local-profile';
    final accountEnabled = (details['account'] as Map)['enabled'] == true;
    final question = details['question'] as Map?;
    final run = details['run'] as String?;
    final companion = details['companionRoute'] as Map?;
    final companionSelected =
        (companion?['target'] as Map?)?['session'] == widget.session;
    return AlertDialog(
      title: const Text('Channel activity'),
      content: SizedBox(
        width: 420,
        child: SingleChildScrollView(
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            mainAxisSize: MainAxisSize.min,
            children: [
              Text(
                private
                    ? 'Private channel conversation'
                    : 'Group channel conversation',
              ),
              if (private)
                SwitchListTile(
                  contentPadding: EdgeInsets.zero,
                  value: shared,
                  title: const Text('Share desktop memory'),
                  onChanged: busy || !accountEnabled
                      ? null
                      : (value) => link(binding, value),
                ),
              if (private && companion != null)
                SwitchListTile(
                  contentPadding: EdgeInsets.zero,
                  value: companionSelected,
                  title: const Text('Deliver check-ins here'),
                  subtitle: const Text(
                    'Uses the hours and frequency in Companionship settings.',
                  ),
                  onChanged: busy || (!accountEnabled && !companionSelected)
                      ? null
                      : (selected) => perform('companionDestination', {
                          'session': selected ? widget.session : null,
                          'bindingRevision': selected
                              ? binding['revision']
                              : null,
                          'revision': companion['revision'],
                        }),
                ),
              if (run != null)
                ...[
                  SelectableText('Turn ID $run'),
                  OutlinedButton(
                    onPressed: busy
                        ? null
                        : () => perform('stop', {'session': widget.session, 'run': run}),
                    child: const Text('Stop turn'),
                  ),
                ],
              if (question != null && run != null)
                _ChannelQuestion(
                  key: ValueKey(question['call']),
                  questions: question['questions'] as List,
                  submit: busy
                      ? null
                      : (answers) => perform('answer', {
                          'session': widget.session,
                          'run': run,
                          'call': question['call'],
                          'answers': answers,
                        }),
                ),
              for (final delivery in details['deliveries'] as List)
                ListTile(
                  dense: true,
                  contentPadding: EdgeInsets.zero,
                  title: Text(switch (delivery['state']) {
                    'accepted' => 'Accepted by the channel',
                    'pending' => 'Waiting to send',
                    'sending' => 'Sending',
                    'uncertain' => 'Delivery unknown. Check the channel.',
                    'refused' => 'Delivery refused',
                    'cancelled' => 'Delivery cancelled',
                    _ => 'Delivery recorded',
                  }),
                  subtitle: Text('Attempts ${delivery['attempts']}'),
                ),
              if (error case final String message)
                Text(
                  message,
                  style: TextStyle(color: Theme.of(context).colorScheme.error),
                ),
            ],
          ),
        ),
      ),
      actions: [
        TextButton(
          onPressed: busy ? null : () => perform(),
          child: const Text('Refresh'),
        ),
        TextButton(
          onPressed: () => Navigator.pop(context),
          child: const Text('Close'),
        ),
      ],
    );
  }
}

class _ChannelQuestion extends StatefulWidget {
  const _ChannelQuestion({
    super.key,
    required this.questions,
    required this.submit,
  });
  final List questions;
  final Future<void> Function(List<String>)? submit;

  @override
  State<_ChannelQuestion> createState() => _ChannelQuestionState();
}

class _ChannelQuestionState extends State<_ChannelQuestion> {
  late final answers = [
    for (final _ in widget.questions) TextEditingController(),
  ];

  @override
  void dispose() {
    for (final answer in answers) {
      answer.dispose();
    }
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => Column(
    crossAxisAlignment: CrossAxisAlignment.start,
    children: [
      for (var index = 0; index < widget.questions.length; index++) ...[
        FieldLabel(
          label: widget.questions[index]['question'] as String,
          child: TextField(
            controller: answers[index],
            onChanged: (_) => setState(() {}),
          ),
        ),
        Wrap(
          spacing: 6,
          children: [
            for (final option in widget.questions[index]['options'] as List)
              ActionChip(
                label: Text(option['label'] as String),
                onPressed: () => setState(
                  () => answers[index].text = option['label'] as String,
                ),
              ),
          ],
        ),
      ],
      FilledButton(
        onPressed:
            widget.submit == null ||
                answers.any((answer) => answer.text.trim().isEmpty)
            ? null
            : () =>
                  widget.submit!(answers.map((answer) => answer.text).toList()),
        child: const Text('Send answer'),
      ),
    ],
  );
}
