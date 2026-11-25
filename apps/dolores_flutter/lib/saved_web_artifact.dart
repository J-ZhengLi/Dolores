import 'dart:io';

import 'package:flutter/material.dart';

import 'chat.dart';
import 'web_panel.dart';

class SavedWebArtifacts extends StatelessWidget {
  final ChatController chat;
  final String session;
  final int message;
  final String text;

  const SavedWebArtifacts({
    super.key,
    required this.chat,
    required this.session,
    required this.message,
    required this.text,
  });

  Future<void> open(BuildContext context) async {
    try {
      final result = await chat.bridge.call({
        'command': 'webPanel',
        'session': session,
        'request': {'action': 'listArtifacts', 'message': message},
      }) as List;
      if (!context.mounted || chat.session != session) return;
      if (result.isEmpty) {
        throw StateError(
          'This reply does not contain a complete GenUI artifact.',
        );
      }
      final Map? artifact = result.length == 1
          ? result.first as Map
          : await showDialog<Map>(
              context: context,
              builder: (dialogContext) => SimpleDialog(
                title: const Text('GenUI artifacts'),
                children: [
                  for (final item in result)
                    SimpleDialogOption(
                      onPressed: () => Navigator.pop(dialogContext, item as Map),
                      child: Text('Artifact ${(item['block'] as int) + 1}'),
                    ),
                ],
              ),
            );
      if (artifact == null || !context.mounted || chat.session != session) {
        return;
      }
      await showBoundWebPanel(
        context,
        bridge: chat.bridge,
        session: session,
        title: 'GenUI',
        original: artifact['spec'] as String,
        request: {
          'action': 'openArtifact',
          'source': {
            'session': session,
            'message': message,
            'block': artifact['block'],
            'digest': artifact['digest'],
          },
        },
        isCurrent: () => chat.session == session,
        onSubmit: () async {
          await chat.refreshInputs();
          if (chat.session == session) await chat.dispatchNextInput();
        },
        runControls: ListenableBuilder(
          listenable: chat,
          builder: (_, _) => TextButton(
            onPressed: chat.session == session && chat.busy && !chat.stopping
                ? chat.stop
                : null,
            child: const Text('Stop turn'),
          ),
        ),
      );
    } catch (error) {
      if (!context.mounted) return;
      await showDialog<void>(
        context: context,
        builder: (dialogContext) => AlertDialog(
          title: const Text('GenUI unavailable'),
          content: SizedBox(
            width: 500,
            child: SingleChildScrollView(
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                mainAxisSize: MainAxisSize.min,
                children: [
                  Text(error.toString()),
                  const SizedBox(height: 12),
                  SelectableText(text),
                ],
              ),
            ),
          ),
          actions: [
            TextButton(
              onPressed: () => Navigator.pop(dialogContext),
              child: const Text('Close'),
            ),
          ],
        ),
      );
    }
  }

  @override
  Widget build(BuildContext context) =>
      Platform.isWindows &&
          (text.contains('```dsh-ui') ||
              text.contains('~~~dsh-ui') ||
              text.contains('``` dsh-ui') ||
              text.contains('~~~ dsh-ui'))
      ? TextButton(
          onPressed: () => open(context),
          child: const Text('Open GenUI'),
        )
      : const SizedBox.shrink();
}
