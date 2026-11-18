import 'dart:convert';
import 'dart:io';

import 'package:dolores_flutter/bridge.dart';
import 'package:dolores_flutter/plugin_bundles.dart';
import 'package:dolores_flutter/theme.dart';
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';

void main() {
  testWidgets(
    'native plugin inspection install and enable through rendered controls',
    (tester) async {
      tester.view.physicalSize = const Size(650, 850);
      tester.view.devicePixelRatio = 1;
      addTearDown(tester.view.resetPhysicalSize);
      addTearDown(tester.view.resetDevicePixelRatio);
      final bridge = (await tester.runAsync(() async {
        final bridge = NativeBridge();
        await bridge.open(
          testLibrary: Platform.environment['DOLORES_AUDIT_LIBRARY'],
        );
        return bridge;
      }))!;
      Future<dynamic> call(String action) async => tester.runAsync(
        () => bridge.call({
          'command': 'pluginBundles',
          'session': '',
          'scope': 'global',
          'request': {'action': action},
        }),
      );
      Future<void> settled() async {
        final end = DateTime.now().add(const Duration(seconds: 30));
        while (DateTime.now().isBefore(end)) {
          await tester.runAsync(
            () => Future<void>.delayed(const Duration(milliseconds: 25)),
          );
          await tester.pump(const Duration(milliseconds: 100));
          if (find.byType(LinearProgressIndicator).evaluate().isEmpty) {
            await tester.pumpAndSettle();
            return;
          }
        }
        fail('Native rendered plugin operation exceeded its fixture deadline.');
      }

      Future<void> press(String key) async {
        final target = find.byKey(Key(key));
        if (target.evaluate().isEmpty) {
          await tester.scrollUntilVisible(
            target,
            160,
            scrollable: find
                .descendant(
                  of: find.byKey(const Key('plugins-scroll')),
                  matching: find.byType(Scrollable),
                )
                .first,
          );
        }
        await tester.ensureVisible(target);
        await tester.tap(target);
        await tester.pump();
        await settled();
      }

      try {
        final source =
            '${Platform.environment['DOLORES_PLUGIN_CORPUS']!}/superpowers.zip';
        await tester.pumpWidget(
          MaterialApp(
            theme: doloresTheme(false),
            home: Scaffold(
              body: PluginBundles(
                bridge: bridge,
                chooseSource: (_) async => source,
              ),
            ),
          ),
        );
        await tester.pump();
        await settled();
        await press('add-plugin');
        await tester.enterText(
          find.byKey(const Key('plugin-location')),
          source,
        );
        await press('inspect-plugin');
        expect(find.byKey(const Key('install-plugin')), findsOneWidget);
        expect((await call('list'))['plugins'], isEmpty);
        await press('install-plugin');
        final installed = await call('list');
        expect(installed['plugins'].length, 1);
        expect(installed['plugins'][0]['installation']['enabled'], false);
        expect(
          installed['plugins'][0]['installation']['versions'][0]['source']['archiveDigest'],
          'e82e5293d5609dd5214c2f0cadd9aab6cc059800b245865a2c892b252a5beee3',
        );
        await press('toggle-plugin');
        final active = await call('list');
        expect(active['plugins'][0]['status'], 'active');
        expect(
          active['plugins'][0]['installation']['versions'][0]['snapshot']['manifest']['skills']
              .length,
          15,
        );
        await press('toggle-plugin');
        expect((await call('list'))['plugins'][0]['status'], 'installed');
        final root = Directory(Platform.environment['DOLORES_DATA_DIR']!)
            .parent;
        await tester.runAsync(() async {
          await File('${root.path}/plugin-bundles-receipt.json').writeAsString(
            jsonEncode({
              'nativeBridge': true,
              'renderedControls': true,
              'installedOnce': true,
              'skills': 15,
              'enableDisable': true,
              'liveModel': false,
              'scriptsExecuted': 0,
            }),
          );
        });
        expect(tester.takeException(), isNull);
      } finally {
        await tester.pumpWidget(const SizedBox.shrink());
        await tester.runAsync(() => bridge.close());
      }
    },
    skip:
        !Platform.isWindows ||
        Platform.environment['DOLORES_AUDIT_LIBRARY'] == null ||
        Platform.environment['DOLORES_PLUGIN_CORPUS'] == null,
  );
}
