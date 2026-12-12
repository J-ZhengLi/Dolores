import 'dart:convert';

import 'package:dolores_flutter/chat.dart';
import 'package:dolores_flutter/main.dart';
import 'package:dolores_flutter/tool_activity.dart';
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';

import 'continuation_test.dart' show PausedBridge;

Map<String, dynamic> receipt({
  int? exit = 1,
  String reason = 'completed',
  bool shortened = false,
}) => {
  'callId': 'check', 'name': 'run_command', 'target': 'node',
  'status':
      'completed', // Legacy persisted receipts still show the actual result.
  'command': {
    'program': 'node',
    'args': ['check.cjs'],
  },
  'content': jsonEncode({
    'reason': reason,
    'exitCode': exit,
    'truncated': shortened,
    'stdout': '',
    'stderr': 'Assertion failed 世界',
  }),
};

void main() {
  testWidgets('a repair keeps earlier failures available for inspection', (
    tester,
  ) async {
    await tester.pumpWidget(
      MaterialApp(
        home: Scaffold(
          body: WorkResults(
            commandReview: false,
            work: {
              'items': [
                {'name': 'run_command', 'target': 'node', 'status': 'failed'},
                {
                  'name': 'edit_text_file',
                  'target': 'sum.cjs',
                  'status': 'edited',
                },
                {
                  'name': 'run_command',
                  'target': 'node',
                  'status': 'completed',
                },
                {
                  'name': 'command_session',
                  'target': 'git',
                  'status': 'completed',
                },
              ],
              'unresolved': false,
              'omitted': false,
            },
          ),
        ),
      ),
    );
    expect(find.textContaining('No command check'), findsNothing);
    expect(find.textContaining('still needs review'), findsNothing);
    expect(find.text('Exited 0 · node'), findsOneWidget);
    await tester.tap(find.text('1 earlier action'));
    await tester.pumpAndSettle();
    expect(find.text('Failed · node'), findsOneWidget);
  });

  testWidgets('saved work survives an empty tool list after Continue', (
    tester,
  ) async {
    final chat = ChatController(PausedBridge())
      ..loading = false
      ..messages = [
        {
          'id': 2,
          'role': 'assistant',
          'content': 'All checks passed.',
          'metadata': {
            'agent': {
              'modelCalls': 1,
              'tools': [],
              'steps': [],
              'work': {
                'items': [
                  {'name': 'run_command', 'target': 'node', 'status': 'failed'},
                  {
                    'name': 'edit_text_file',
                    'target': 'sum.cjs',
                    'status': 'edited',
                  },
                  {'name': 'run_command', 'target': 'node', 'status': 'denied'},
                ],
                'unresolved': true,
                'omitted': true,
              },
            },
          },
        },
      ];
    await tester.pumpWidget(DoloresApp(chat: chat));
    await tester.pumpAndSettle();
    expect(find.textContaining('No command check'), findsOneWidget);
    expect(find.textContaining('Edited · sum.cjs'), findsOneWidget);
    expect(find.textContaining('Failed · node'), findsOneWidget);
    expect(find.textContaining('Denied · node'), findsOneWidget);
    expect(find.textContaining('Earlier actions'), findsOneWidget);
    expect(find.textContaining('still needs review'), findsOneWidget);
    await tester.pumpWidget(const SizedBox());
    chat.dispose();
  });

  testWidgets('a saved claim cannot hide a missing check after an edit', (
    tester,
  ) async {
    final chat = ChatController(PausedBridge())
      ..loading = false
      ..messages = [
        {
          'id': 1,
          'role': 'user',
          'content': 'Create sum.cjs and run node check.cjs.',
        },
        {
          'id': 2,
          'role': 'assistant',
          'content': 'All checks passed. The task is complete.',
          'metadata': {
            'agent': {
              'modelCalls': 3,
              'tools': [
                receipt(exit: 0),
                {
                  'callId': 'created',
                  'name': 'create_text_file',
                  'target': 'sum.cjs',
                  'status': 'created',
                  'content': '{"applied":true,"bytesAfter":32}',
                },
              ],
              'toolSteps': [1, 2],
              'steps': [],
            },
          },
        },
      ];
    await tester.pumpWidget(DoloresApp(chat: chat));
    await tester.pumpAndSettle();
    expect(find.textContaining('No command check'), findsOneWidget);
    await tester.pumpWidget(const SizedBox());
    chat.dispose();
  });

  testWidgets(
    'reused tool IDs retain earlier failures beside the new receipt',
    (tester) async {
      final chat = ChatController(PausedBridge())
        ..loading = false
        ..messages = [
          {
            'id': 1,
            'role': 'assistant',
            'content': 'Verification finished.',
            'metadata': {
              'paused': {
                'reason': 'commandReview',
                'receipts': [receipt(), receipt(exit: 0)],
              },
              'agent': {
                'tools': [receipt(exit: 0)],
                'toolSteps': [1],
                'steps': [],
              },
            },
          },
        ];
      await tester.pumpWidget(DoloresApp(chat: chat));
      await tester.pumpAndSettle();
      final groups = find.widgetWithText(ExpansionTile, 'Command · node');
      expect(groups, findsNWidgets(2));
      await tester.tap(groups.last);
      await tester.pumpAndSettle();
      await tester.tap(groups.first);
      await tester.pumpAndSettle();
      expect(find.text('· Failed · exit 1'), findsOneWidget);
      expect(find.text('· Exited 0'), findsOneWidget);
      await tester.tap(find.text('· Failed · exit 1'));
      await tester.pumpAndSettle();
      expect(find.textContaining('Assertion failed 世界'), findsOneWidget);
      await tester.pumpWidget(const SizedBox());
      chat.dispose();
    },
  );
  test(
    'Command status uses exit and capture evidence, including old records',
    () {
      final edit = {'name': 'edit_text_file', 'status': 'edited'};
      expect(missingCommandCheck([edit, receipt(exit: 0)]), isFalse);
      expect(missingCommandCheck([receipt(exit: 0), edit]), isTrue);
      expect(
        missingCommandCheck([
          edit,
          {...receipt(), 'status': 'denied'},
        ]),
        isTrue,
      );
      expect(
        missingCommandCheck([
          {'name': 'read_text_file', 'status': 'read'},
        ]),
        isFalse,
      );
      expect(toolStatus(receipt(exit: 0)), 'Exited 0');
      expect(toolStatus(receipt()), 'Failed · exit 1');
      expect(
        toolStatus(receipt(exit: 0, shortened: true)),
        'Verification incomplete',
      );
      expect(
        toolStatus(receipt(reason: 'timedOut', exit: null)),
        'Verification incomplete',
      );
      expect(
        toolStatus({...receipt(), 'content': 'All checks passed'}),
        'Verification incomplete',
      );
      expect(toolStatus({...receipt(), 'status': 'denied'}), 'denied');
      final withdrawn = {...receipt(exit: 0), 'status': 'superseded'};
      expect(toolStatus(withdrawn), 'superseded');
      expect(missingCommandCheck([edit, withdrawn]), isTrue);
      for (final supervised in [false, true]) {
        final result = {
          'reason': 'completed',
          'state': 'completed',
          'exitCode': 0,
          'truncated': false,
          'cleanupComplete': false,
        };
        String status() => toolStatus({
          ...receipt(),
          if (supervised) 'name': 'command_session',
          'content': jsonEncode(supervised ? {'session': result} : result),
        });
        expect(status(), 'Verification incomplete');
        result['cleanupComplete'] = true;
        expect(status(), 'Exited 0');
        result['exitCode'] = 1;
        expect(status(), 'Failed · exit 1');
      }
      expect(
        toolResultText({...receipt(), 'status': 'failed'}),
        contains('Assertion failed 世界'),
      );
    },
  );

  testWidgets(
    'Compact repair shows inherited failure despite a model success claim and protects the draft',
    (tester) async {
      tester.view.physicalSize = const Size(620, 700);
      tester.view.devicePixelRatio = 1;
      addTearDown(tester.view.resetPhysicalSize);
      addTearDown(tester.view.resetDevicePixelRatio);
      for (final brightness in Brightness.values) {
        final bridge = PausedBridge();
        final chat = ChatController(bridge)
          ..loading = false
          ..configured = true
          ..session = 'fixture'
          ..messages = [
            {
              'id': 1,
              'role': 'assistant',
              'content': 'Everything passed.',
              'metadata': {
                'paused': {
                  'reason': 'commandReview',
                  'task': 'Repair',
                  'receipts': [
                    {
                      'callId': 'created',
                      'name': 'create_text_file',
                      'target': 'sum.cjs',
                      'status': 'created',
                      'content': jsonEncode({
                        'applied': true,
                        'bytesAfter': 32,
                      }),
                    },
                    receipt(),
                  ],
                },
                'agent': {'tools': [], 'steps': []},
              },
            },
          ];
        await tester.pumpWidget(
          DoloresApp(
            chat: chat,
            themeMode: brightness == Brightness.dark
                ? ThemeMode.dark
                : ThemeMode.light,
          ),
        );
        await tester.pumpAndSettle();
        expect(find.text('Repair and verify'), findsOneWidget);
        expect(find.textContaining('A command failed'), findsOneWidget);
        expect(find.text('Earlier tool results'), findsOneWidget);
        await tester.tap(find.textContaining('2 tool executions'));
        await tester.pumpAndSettle();
        expect(find.text('· Failed · exit 1'), findsOneWidget);
        expect(find.textContaining('· sum.cjs'), findsOneWidget);
        await tester.tap(find.text('Command · node'));
        await tester.pumpAndSettle();
        expect(find.textContaining('Assertion failed 世界'), findsOneWidget);
        await tester.enterText(
          find.byKey(const Key('composer')),
          'Keep my draft',
        );
        await tester.pump();
        expect(
          tester
              .widget<TextButton>(find.byKey(const Key('continue-task')))
              .onPressed,
          isNull,
        );
        await chat.continueTask(1);
        expect(chat.draft, 'Keep my draft');
        expect(bridge.commands.where((c) => c['command'] == 'start'), isEmpty);
        await tester.enterText(find.byKey(const Key('composer')), '');
        await tester.pump();
        await tester.ensureVisible(find.byKey(const Key('continue-task')));
        await tester.pumpAndSettle();
        await tester.tap(find.byKey(const Key('continue-task')));
        await tester.pump();
        final start = bridge.commands.lastWhere((c) => c['command'] == 'start');
        expect(start['continuation'], 1);
        expect(start['input'], contains('Repair the failed check'));
        expect(start['input'], contains('same command'));
        expect(start['input'], contains('fresh review'));
        expect(tester.takeException(), isNull);
        await tester.pumpWidget(const SizedBox());
        chat.dispose();
      }
    },
  );
}
