import 'package:flutter/material.dart';

import 'bridge.dart';

class ModelCheckDialog extends StatefulWidget {
  final ChatBridge bridge;
  final String endpoint;
  final String model;
  const ModelCheckDialog({
    super.key,
    required this.bridge,
    required this.endpoint,
    required this.model,
  });

  @override
  State<ModelCheckDialog> createState() => _ModelCheckDialogState();
}

class _ModelCheckDialogState extends State<ModelCheckDialog> {
  int? operation;
  bool stopping = false;
  String? result;

  Future<void> run() async {
    if (operation != null) return;
    final id = DateTime.now().microsecondsSinceEpoch;
    final bridge = widget.bridge;
    setState(() {
      operation = id;
      stopping = false;
      result = null;
    });
    try {
      await bridge.call({
        'command': 'checkModelTools',
        'id': id,
        'preferences': {'baseUrl': widget.endpoint, 'model': widget.model},
      });
      final clock = Stopwatch()..start();
      var cancelled = false;
      // Poll through cancellation so the native owner releases the run.
      while (true) {
        if (!cancelled &&
            (stopping ||
                !mounted ||
                clock.elapsed >= const Duration(seconds: 32))) {
          await bridge.call({'command': 'cancel', 'id': id});
          cancelled = true;
        }
        final List events;
        try {
          events = await bridge.call({'command': 'poll', 'id': id}) as List;
        } catch (_) {
          if (cancelled) rethrow;
          // Cancel and drain on the next poll to release the native run.
          stopping = true;
          continue;
        }
        for (final event in events) {
          if (event['type'] != 'done' || event['id'] != id) continue;
          result =
              event['error'] as String? ??
              (event['compatible'] == true
                  ? 'Streaming worked. The model called the sample tool and returned its result.'
                  : 'Tool support is unconfirmed. Check your connection and try again.');
          return;
        }
        if (clock.elapsed >= const Duration(seconds: 35)) break;
        await Future<void>.delayed(const Duration(milliseconds: 100));
      }
      result = 'Check timed out. Review the connection before trying again.';
    } catch (error) {
      result = error.toString();
    } finally {
      // A fast failure can finish while the original paid-action button is still on screen.
      await WidgetsBinding.instance.endOfFrame;
      if (mounted) setState(() => operation = null);
    }
  }

  @override
  Widget build(BuildContext context) {
    final pending = operation != null;
    return PopScope(
      canPop: !pending,
      child: AlertDialog(
        title: const Text('Check coding tools'),
        scrollable: true,
        content: SizedBox(
          width: 400,
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            mainAxisSize: MainAxisSize.min,
            children: [
              Text(widget.model, style: Theme.of(context).textTheme.titleSmall),
              Text(widget.endpoint),
              const SizedBox(height: 12),
              if (pending || result != null) ...[
                Semantics(
                  liveRegion: true,
                  child: Text(
                    pending ? 'Checking streaming and tool support…' : result!,
                  ),
                ),
                const SizedBox(height: 12),
              ],
              const Text(
                'This may incur charges. Up to two requests, each with a requested limit of 256 output tokens and a 15-second timeout.',
              ),
              const SizedBox(height: 8),
              const Text(
                'Uses a sample lookup and a follow-up answer. No chat, files or commands are shared. Your settings stay unchanged.',
              ),
              if (result != null) ...[
                const SizedBox(height: 8),
                const Text(
                  'This check does not measure coding accuracy or context capacity.',
                ),
              ],
            ],
          ),
        ),
        actions: [
          if (pending)
            TextButton(
              onPressed: stopping
                  ? null
                  : () => setState(() => stopping = true),
              child: Text(stopping ? 'Stopping…' : 'Stop check'),
            )
          else ...[
            TextButton(
              onPressed: () => Navigator.pop(context),
              child: const Text('Close'),
            ),
            FilledButton(
              onPressed: run,
              child: Text(result == null ? 'Run check' : 'Check again'),
            ),
          ],
        ],
      ),
    );
  }
}
