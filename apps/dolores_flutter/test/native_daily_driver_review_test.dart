import 'dart:io';
import 'dart:ui' as ui;

import 'package:dolores_flutter/bridge.dart';
import 'package:dolores_flutter/chat.dart';
import 'package:dolores_flutter/main.dart';
import 'package:flutter/material.dart';
import 'package:flutter/rendering.dart';
import 'package:flutter_test/flutter_test.dart';

import 'support/render_fonts.dart';

void main() {
  final session = Platform.environment['DOLORES_DD_SESSION'];
  setUpAll(() async {
    if (session != null) await loadReviewFonts();
  });
  testWidgets('Reopen one public DD5 attempt without sending another message', (
    tester,
  ) async {
    final env = Platform.environment;
    final data = Directory(env['DOLORES_DATA_DIR']!);
    final output = Directory(env['DOLORES_DD_OUTPUT']!)
        .resolveSymbolicLinksSync();
    expect(
      data.resolveSymbolicLinksSync(),
      startsWith('$output${Platform.pathSeparator}'),
    );
    final expected = File('${data.parent.path}/expected.txt')
        .readAsStringSync();
    final bridge = (await tester.runAsync(() async {
      final bridge = NativeBridge();
      await bridge.open(testLibrary: env['DOLORES_AUDIT_LIBRARY']!);
      return bridge;
    }))!;
    final chat = ChatController(bridge, ownsBridge: false)..loading = false;
    addTearDown(() async {
      chat.dispose();
      await tester.runAsync(bridge.close);
    });
    await tester.runAsync(() async {
      await chat.refresh();
      await chat.select(session!);
    });
    expect(chat.session, session);
    expect(chat.busy, isFalse);
    if (env['DOLORES_DD_EMPTY_CHAT'] == '1') {
      expect(expected, isEmpty);
      expect(chat.messages, isEmpty);
    } else {
      expect(chat.messages.last['role'], 'assistant');
      expect(chat.messages.last['content'] == expected, isTrue);
    }
    tester.view.physicalSize = const Size(1280, 1080);
    tester.view.devicePixelRatio = 1;
    addTearDown(tester.view.resetDevicePixelRatio);
    addTearDown(tester.view.resetPhysicalSize);
    final key = GlobalKey();
    await tester.pumpWidget(DoloresApp(chat: chat, captureKey: key));
    await tester.pumpAndSettle();
    final boundary =
        key.currentContext!.findRenderObject() as RenderRepaintBoundary;
    await tester.runAsync(() async {
      final image = await boundary.toImage();
      try {
        final png = await image.toByteData(format: ui.ImageByteFormat.png);
        File('${data.parent.path}/chat.png')
            .writeAsBytesSync(png!.buffer.asUint8List());
      } finally {
        image.dispose();
      }
    });
    await tester.pumpWidget(const SizedBox.shrink());
  }, skip: session == null);
}
