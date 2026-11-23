import 'package:dolores_flutter/bridge.dart';
import 'package:dolores_flutter/channel_connector.dart';
import 'package:dolores_flutter/channel_conversation.dart';
import 'package:dolores_flutter/theme.dart';
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';

import 'frost_design_test.dart' show capture, viewport;
import 'support/render_fonts.dart';

class ChannelBridge implements ChatBridge {
  bool saved = false, retry = true, answered = false;
  final requests = <Map>[];

  Map conversation() => {
    'binding': {
      'id': 'private',
      'revision': 0,
      'audience': 'private',
      'principal': 'synthetic-owner',
      'memoryScope': {'id': 'isolated'},
    },
    'account': {'enabled': true},
    'companionRoute': {'revision': 0},
    'deliveries': [
      {'state': 'uncertain', 'attempts': 1},
    ],
    if (!answered) 'run': 'fixture-run',
    if (!answered)
      'question': {
        'call': 'fixture-call',
        'questions': [
          {
            'question': 'How much detail do you want?',
            'options': [
              {'label': 'Brief'},
              {'label': 'Detailed'},
            ],
          },
        ],
      },
  };

  @override
  Future<void> open() async {}

  @override
  Future<void> close() async {}

  @override
  Future<dynamic> call(Map<String, dynamic> command) async {
    expect(command['command'], 'channelSettings');
    final request = command['request'] as Map;
    requests.add(request);
    switch (request['action']) {
      case 'create':
        expect(request['config']['secret'], 'fixture-only');
        if (retry) throw StateError('The connector could not be saved.');
        saved = true;
        return null;
      case 'list':
        return {
          'items': [
            if (saved)
              {
                'account': {
                  'id': 'fixture',
                  'installation': 'im',
                  'enabled': true,
                },
                'hasCredential': true,
              },
          ],
        };
      case 'conversation':
        return conversation();
      case 'answer':
        expect(request['run'], 'fixture-run');
        expect(request['call'], 'fixture-call');
        expect(request['answers'], ['Brief']);
        answered = true;
        return null;
      default:
        throw StateError('Unexpected fixture request');
    }
  }
}

void main() {
  setUpAll(loadReviewFonts);
  testWidgets('connector keeps its draft after a failed save', (tester) async {
    viewport(tester, const Size(1100, 820));
    final render = GlobalKey(), bridge = ChannelBridge();
    await tester.pumpWidget(
      RepaintBoundary(
        key: render,
        child: MaterialApp(
          debugShowCheckedModeBanner: false,
          theme: doloresTheme(false),
          home: Scaffold(
            body: Center(
              child: SizedBox(
                width: 520,
                child: ChannelConnector(
                  bridge: bridge,
                  installation: 'im',
                  revision: 1,
                  serviceRunning: false,
                  onChanged: () {},
                ),
              ),
            ),
          ),
        ),
      ),
    );
    await tester.pumpAndSettle();
    await tester.tap(find.text('Set up Feishu or Lark'));
    await tester.pumpAndSettle();
    await capture(tester, render, 'hc05-connector');
    final input = find.byType(TextFormField);
    for (final (index, value) in [
      'cli_fixture',
      'ou_bot',
      'ou_owner',
      'fixture-only',
    ].indexed) {
      await tester.enterText(input.at(index), value);
    }
    await tester.tap(find.text('Save connector'));
    await tester.pumpAndSettle();
    expect(find.textContaining('could not be saved'), findsOneWidget);
    expect(find.text('cli_fixture'), findsOneWidget);
    bridge.retry = false;
    await tester.tap(find.text('Save connector'));
    await tester.pumpAndSettle();
    expect(find.text('Use Start services to listen'), findsOneWidget);
    expect(bridge.saved, isTrue);
  });

  testWidgets(
    'channel activity exposes a durable question and uncertain delivery',
    (tester) async {
      viewport(tester, const Size(780, 700));
      final render = GlobalKey(), bridge = ChannelBridge();
      await tester.pumpWidget(
        RepaintBoundary(
          key: render,
          child: MaterialApp(
            debugShowCheckedModeBanner: false,
            theme: doloresTheme(true),
            home: Scaffold(
              body: ChannelConversation(
                bridge: bridge,
                session: 'fixture-session',
                initial: bridge.conversation(),
              ),
            ),
          ),
        ),
      );
      await tester.pumpAndSettle();
      expect(find.text('Delivery unknown. Check the channel.'), findsOneWidget);
      await capture(tester, render, 'hc05-channel-activity');
      await tester.tap(find.text('Brief'));
      await tester.pump();
      await tester.tap(find.text('Send answer'));
      await tester.pumpAndSettle();
      expect(bridge.answered, isTrue);
      expect(find.text('Delivery unknown. Check the channel.'), findsOneWidget);
    },
  );
}
