import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:dolores_flutter/theme.dart';
import 'package:dolores_flutter/web_panel.dart';
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';

import 'frost_design_test.dart' show capture, viewport;
import 'support/render_fonts.dart';

void main() {
  if (const String.fromEnvironment('DESIGN_RENDER_DIR').isNotEmpty) {
    setUpAll(loadReviewFonts);
  }

  testWidgets('review binds one action and a failed panel keeps its source', (
    tester,
  ) async {
    viewport(tester, const Size(560, 480));
    final render = GlobalKey();
    const channel = MethodChannel('dolores/web-panel');
    const codec = StandardMethodCodec();
    final messenger = tester.binding.defaultBinaryMessenger;
    final operations = <String>[];
    final outgoing = <Map>[];
    final requests = <Map<String, Object?>>[];
    String? token;
    messenger.setMockMethodCallHandler(channel, (call) async {
      operations.add(call.method);
      if (call.method == 'open') token = call.arguments['token'] as String;
      if (call.method == 'post') {
        outgoing.add(jsonDecode(call.arguments['json'] as String) as Map);
      }
      return null;
    });
    addTearDown(() => messenger.setMockMethodCallHandler(channel, null));

    Future<void> event(String method, String data) async {
      await messenger.handlePlatformMessage(
        channel.name,
        codec.encodeMethodCall(
          MethodCall(method, {'token': token, 'data': data}),
        ),
        null,
      );
      await tester.pump();
    }

    Future<void> message(
      String type, [
      Map<String, Object?> fields = const {},
    ]) => event('message', jsonEncode({'v': 1, 'type': type, ...fields}));

    await tester.pumpWidget(
      RepaintBoundary(
        key: render,
        child: MaterialApp(
          debugShowCheckedModeBanner: false,
          theme: doloresTheme(false),
          builder: (context, child) => MediaQuery(
            data: MediaQuery.of(context).copyWith(disableAnimations: true),
            child: child!,
          ),
          home: Builder(
            builder: (context) => TextButton(
              onPressed: () => unawaited(
                showWebPanel(
                  context,
                  title: 'GenUI',
                  content: const {'kind': 'artifact'},
                  original: 'Saved source',
                  onRequest: (request) async => requests.add(request),
                ),
              ),
              child: const Text('Open'),
            ),
          ),
        ),
      ),
    );
    await tester.tap(find.text('Open'));
    await tester.pump();
    await message('ready');
    await message('rendered');
    expect(
      outgoing.firstWhere((item) => item['type'] == 'open')['reducedMotion'],
      true,
    );
    await message('action', {
      'name': 'choose_pickup',
      'interaction': 'first',
      'payload': {'label': 'Local pickup'},
    });
    await message('action', {
      'name': 'choose_delivery',
      'interaction': 'second',
      'payload': {'label': 'Delivery'},
    });
    expect(requests, isEmpty);
    expect(
      find.textContaining('Local pickup', findRichText: true),
      findsOneWidget,
    );
    expect(find.textContaining('choose_delivery'), findsNothing);
    await capture(tester, render, 'hc06-compact-action-review');
    await tester.tap(find.text('Send to chat'));
    await tester.pump();
    expect(requests.single, {
      'operation': 'submit',
      'name': 'choose_pickup',
      'interaction': 'first',
      'payload': {'label': 'Local pickup'},
    });

    await event('failure', 'The plugin browser stopped.');
    expect(find.text('The plugin browser stopped.'), findsOneWidget);
    expect(find.text('Saved source', findRichText: true), findsOneWidget);
    await capture(tester, render, 'hc06-compact-source-recovery');
    expect(operations.where((method) => method == 'close'), hasLength(1));
    await tester.tap(find.byTooltip('Close panel'));
    await tester.pumpAndSettle();
    expect(find.text('Open'), findsOneWidget);

    await tester.tap(find.text('Open'));
    await tester.pump();
    await message('close');
    expect(find.byTooltip('Close panel'), findsOneWidget);
    await message('ready');
    await message('rendered');
    await message('close');
    await tester.pumpAndSettle();
    expect(find.byTooltip('Close panel'), findsNothing);
    expect(operations.where((method) => method == 'close'), hasLength(2));
  }, skip: !Platform.isWindows);
}
