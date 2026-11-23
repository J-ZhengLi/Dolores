import 'package:dolores_flutter/chat.dart';
import 'package:dolores_flutter/history_import.dart';
import 'package:dolores_flutter/theme.dart';
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';

import 'app_host_test.dart' show HostBridge;
import 'frost_design_test.dart' show capture, viewport;
import 'support/render_fonts.dart';

class ImportBridge extends HostBridge {
  bool stageFails = true, publishFails = true;
  int publications = 0;
  final actions = <Map>[];

  Map<String, dynamic> batch(bool published) => {
    'id': 'archive',
    'format': 'dsh-zip',
    'sourceVersion': '4',
    'sourceSession': 'source',
    'importerVersion': 'dsh-zip/1',
    'digest': 'sha256:fixture',
    'title': 'Archived design discussion',
    'recordCount': 2,
    'streams': [
      {'id': 'source', 'kind': 'session'},
    ],
    'resources': [
      {'id': 'figure', 'entry': 'media/figure.png', 'availability': 'missing'},
    ],
    'warnings': ['One image is unavailable.'],
    'published': published,
  };

  @override
  Future<dynamic> call(Map<String, dynamic> command) async {
    if (command['command'] != 'historyImport') return super.call(command);
    final request = command['request'] as Map;
    actions.add(request);
    switch (request['action']) {
      case 'search':
        return {'items': []};
      case 'stage':
        if (stageFails) throw StateError('The source file is incomplete.');
        expect(request['format'], 'dsh-zip');
        return batch(false);
      case 'publish':
        publications++;
        if (publishFails) {
          throw StateError('The archive remains available for retry.');
        }
        return batch(true);
      case 'items':
        final next = request['after'] == 0;
        return {
          'nextAfter': next ? null : 0,
          'items': [
            {
              'position': next ? 1 : 0,
              'record': {
                'kind': next ? 'answer' : 'question',
                'text': next ? 'A retained answer' : 'Review the layout',
                'role': next ? 'assistant' : 'user',
                'payload': {'type': next ? 'answer' : 'question'},
              },
            },
          ],
        };
      case 'previewBranch':
        return {
          'range': request['range'],
          'draft': 'Selected history for context\n\n> Review the layout',
          'included': 1,
          'omittedEvidence': 2,
          'omittedForSize': 0,
        };
      case 'createBranch':
        expect(request['kind'], 'temporary');
        expect(request['model'], 'fixture');
        return {
          'session': {'id': 'new-branch'},
        };
    }
    throw StateError('Unexpected action');
  }
}

void main() {
  setUpAll(loadReviewFonts);

  testWidgets(
    'history import recovers preview and publication and opens the reviewed branch',
    (tester) async {
      viewport(tester, const Size(760, 620));
      final bridge = ImportBridge();
      final chat = ChatController(bridge)
        ..model = 'fixture'
        ..enabledModels = ['fixture'];
      final render = GlobalKey();
      addTearDown(chat.dispose);
      String? opened;
      await tester.pumpWidget(
        RepaintBoundary(
          key: render,
          child: MaterialApp(
            debugShowCheckedModeBanner: false,
            theme: doloresTheme(false),
            home: Scaffold(
              body: Builder(
                builder: (context) => TextButton(
                  onPressed: () async => opened = await showDialog<String>(
                    context: context,
                    builder: (_) => HistoryImports(
                      chat: chat,
                      chooseSource: (_) async => 'C:/fixture/session.zip',
                    ),
                  ),
                  child: const Text('Open imports'),
                ),
              ),
            ),
          ),
        ),
      );
      await tester.tap(find.text('Open imports'));
      await tester.pumpAndSettle();
      await tester.tap(find.text('Choose DSH ZIP'));
      await tester.pumpAndSettle();
      expect(
        find.textContaining('The source file is incomplete'),
        findsOneWidget,
      );
      bridge.stageFails = false;
      await tester.tap(find.text('Choose DSH ZIP'));
      await tester.pumpAndSettle();
      expect(find.text('Archived design discussion'), findsOneWidget);
      expect(bridge.publications, 0);
      await capture(tester, render, 'hc04-import-preview');
      await tester.tap(find.text('Publish history'));
      await tester.pumpAndSettle();
      expect(
        find.textContaining('remains available for retry'),
        findsOneWidget,
      );
      expect(find.text('Archived design discussion'), findsOneWidget);
      bridge.publishFails = false;
      await tester.tap(find.text('Publish history'));
      await tester.pumpAndSettle();
      expect(find.text('Review the layout'), findsOneWidget);
      await tester.ensureVisible(find.text('Next page'));
      await tester.tap(find.text('Next page'));
      await tester.pumpAndSettle();
      expect(find.text('A retained answer'), findsOneWidget);
      await tester.ensureVisible(find.text('Previous page'));
      await tester.tap(find.text('Previous page'));
      await tester.pumpAndSettle();
      expect(find.text('Review the layout'), findsOneWidget);
      await tester.ensureVisible(find.text('Preview continuation'));
      await tester.tap(find.text('Preview continuation'));
      await tester.pumpAndSettle();
      expect(find.textContaining('2 evidence items'), findsOneWidget);
      await capture(tester, render, 'hc04-continuation-review');
      await tester.ensureVisible(find.text('Create continuation'));
      await tester.tap(find.text('Create continuation'));
      await tester.pumpAndSettle();
      expect(opened, 'new-branch');
      expect(
        bridge.actions
            .where((action) => action['action'] == 'createBranch')
            .length,
        1,
      );
    },
  );
}
