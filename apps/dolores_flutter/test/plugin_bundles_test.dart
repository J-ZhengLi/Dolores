import 'package:dolores_flutter/bridge.dart';
import 'package:dolores_flutter/plugin_bundles.dart';
import 'package:dolores_flutter/theme.dart';
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';

import 'frost_design_test.dart' show capture, viewport;
import 'support/render_fonts.dart';

const digest =
    'aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa';
Map<String, dynamic> snapshot() => {
  'digest': digest,
  'manifest': {
    'name': 'example',
    'version': '1.0',
    'ecosystem': 'codex',
    'skills': [
      {
        'name': 'review',
        'description': 'Review a project and preserve useful evidence.',
      },
    ],
    'components': [],
  },
  'resources': [
    {'path': 'skills/review/SKILL.md', 'bytes': 120, 'digest': digest},
  ],
};

class PluginBridge implements ChatBridge {
  final calls = <Map<String, dynamic>>[];
  bool installed = false,
      enabled = false,
      failInstall = false,
      pending = false,
      canceled = false;
  bool needsBuild = false, built = false, retainedArchive = false;
  bool dsh = false;
  String services = 'stopped';
  int revision = 1;
  Map<String, dynamic> view() => {
    'status': enabled ? 'active' : 'installed',
    if (dsh) 'hasDshServices': true,
    if (dsh) 'services': {'state': services},
    'installation': {
      'id': 'plugin',
      'namespace': 'example',
      'ecosystem': dsh ? 'dsh' : 'codex',
      'revision': revision,
      'enabled': enabled,
      'disabledSkills': [],
      'activeDigest': enabled ? digest : null,
      'versions': [
        {
          'snapshot': snapshot(),
          'source': {'kind': 'archive', 'location': 'C:/public/plugin.zip'},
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
    calls.add(command);
    final request = command['request'] as Map;
    switch (request['action']) {
      case 'list':
        return {
          'plugins': [if (installed) view()],
          'recovery': [],
          'unused': [
            if (retainedArchive) {'kind': 'archive', 'digest': digest},
          ],
        };
      case 'inspect':
        return {'id': 'inspection', 'running': true};
      case 'build':
        built = true;
        return {'id': 'build', 'running': true};
      case 'reviewUnused':
        return {
          'token': 'unused-review',
          'inventory': {
            'files': [
              {'path': digest},
            ],
          },
          'path': 'C:/private/plugin-bundles/archives/$digest',
        };
      case 'removeRecovery':
        retainedArchive = false;
        return {'removed': true};
      case 'poll':
        return {
          'running': pending && !canceled,
          'progress': {
            'phase': canceled ? 'canceled' : 'inspecting',
            'bytes': 123,
          },
          'error': canceled
              ? 'Inspection canceled. Partial bytes remain.'
              : null,
          'review': canceled
              ? null
              : {
                  'token': 'review',
                  'snapshot': snapshot(),
                  if (needsBuild)
                    'buildPlan': {
                      'script': 'scripts/build.mjs',
                      'output': 'lib/index.js',
                      'runtime': 'C:/Node/node.exe',
                      'timeoutSeconds': 30,
                      'inputDigest': digest,
                      'runtimeDigest': digest,
                    },
                  if (built) 'built': {'nodeVersion': '24.22.1'},
                  'source': {
                    'kind': 'archive',
                    'location': 'C:/public/plugin.zip',
                  },
                },
        };
      case 'cancel':
        canceled = true;
        return {};
      case 'install':
        if (failInstall) {
          throw StateError(
            'Save failed. Retry Install; verified files remain.',
          );
        }
        installed = true;
        return view();
      case 'activate':
        enabled = request['enabled'] as bool;
        revision++;
        return view();
      case 'startServices':
        services = 'starting';
        return {'state': services};
      case 'serviceStatus':
        return {'state': services};
      case 'stopServices':
        services = 'stopped';
        return {'state': services};
      case 'setSkill':
        revision++;
        return view();
      case 'remove':
        installed = false;
        return {'removed': true, 'warnings': []};
      default:
        throw StateError('Unexpected request $request');
    }
  }
}

Future<void> show(
  WidgetTester tester,
  PluginBridge bridge, {
  required GlobalKey key,
  bool dark = false,
}) async {
  await tester.pumpWidget(
    MaterialApp(
      theme: doloresTheme(dark),
      home: RepaintBoundary(
        key: key,
        child: Scaffold(
          body: PluginBundles(
            bridge: bridge,
            chooseSource: (_) async => 'C:/public/plugin.zip',
          ),
        ),
      ),
    ),
  );
  await tester.pumpAndSettle();
}

Future<void> tap(WidgetTester tester, Finder finder) async {
  if (finder.evaluate().isEmpty) {
    await tester.scrollUntilVisible(
      finder,
      160,
      scrollable: find
          .descendant(
            of: find.byKey(const Key('plugins-scroll')),
            matching: find.byType(Scrollable),
          )
          .first,
    );
  }
  await tester.ensureVisible(finder);
  await tester.pumpAndSettle();
  await tester.tap(finder);
  await tester.pumpAndSettle();
}

void main() {
  setUpAll(loadReviewFonts);
  testWidgets('DSH services start with chat consent and stop separately', (
    tester,
  ) async {
    viewport(tester, const Size(650, 800));
    final bridge = PluginBridge()
      ..dsh = true
      ..installed = true
      ..enabled = true;
    final key = GlobalKey();
    await show(tester, bridge, key: key);
    await tap(tester, find.text('example'));
    await capture(tester, key, 'hc03-start-services');
    await tester.tap(find.text('Start services'));
    await tester.pump();
    await tester.pump(const Duration(milliseconds: 350));
    expect(find.text('Start plugin services in this chat?'), findsOneWidget);
    expect(
      bridge.calls.where((c) => c['request']['action'] == 'startServices'),
      isEmpty,
    );
    await tester.tap(find.widgetWithText(FilledButton, 'Start services'));
    await tester.pumpAndSettle();
    expect(find.text('Starting services…'), findsOneWidget);
    bridge.services = 'running';
    await tester.pump(const Duration(seconds: 1));
    await tester.pumpAndSettle();
    await tap(tester, find.text('Stop services'));
    expect(find.text('Start services'), findsOneWidget);
    expect(bridge.enabled, isTrue);
  });
  testWidgets('reviewed build requires a separate install action', (
    tester,
  ) async {
    final bridge = PluginBridge()..needsBuild = true;
    final key = GlobalKey();
    await show(tester, bridge, key: key);
    await tap(tester, find.byKey(const Key('add-plugin')));
    await tap(tester, find.text('Choose archive'));
    await tap(tester, find.byKey(const Key('inspect-plugin')));
    expect(find.byKey(const Key('build-plugin')), findsOneWidget);
    expect(find.byKey(const Key('install-plugin')), findsNothing);
    expect(bridge.built, false);

    await tap(tester, find.byKey(const Key('build-plugin')));
    expect(find.byKey(const Key('install-plugin')), findsOneWidget);
    expect(bridge.installed, false);
    await tap(tester, find.byKey(const Key('install-plugin')));
    expect(bridge.installed, true);
  });

  testWidgets('unused archive removal requires reviewing the retained file', (
    tester,
  ) async {
    final bridge = PluginBridge()..retainedArchive = true;
    await show(tester, bridge, key: GlobalKey());
    await tap(tester, find.text('Recovery'));
    await tap(tester, find.text('Unused source archive'));
    expect(find.text('1 file'), findsOneWidget);
    expect(bridge.retainedArchive, true);
    await tap(tester, find.byKey(const Key('remove-plugin-recovery')));
    expect(find.text('Retained files removed.'), findsOneWidget);
    expect(bridge.retainedArchive, false);
  });
  testWidgets(
    'failed install retains source and review for keyboard retry; enable is separate',
    (tester) async {
      viewport(tester, const Size(650, 800));
      final bridge = PluginBridge()..failInstall = true;
      final key = GlobalKey();
      await show(tester, bridge, key: key);
      await tap(tester, find.byKey(const Key('add-plugin')));
      await tester.enterText(
        find.byKey(const Key('plugin-location')),
        'C:/public/plugin.zip',
      );
      await tap(tester, find.byKey(const Key('inspect-plugin')));
      await tap(tester, find.byKey(const Key('install-plugin')));
      expect(find.textContaining('Save failed.'), findsOneWidget);
      expect(find.byKey(const Key('install-plugin')), findsOneWidget);
      expect(
        tester
            .widget<TextField>(find.byKey(const Key('plugin-location')))
            .controller!
            .text,
        'C:/public/plugin.zip',
      );
      expect(bridge.enabled, false);
      bridge.failInstall = false;
      final button = find.byKey(const Key('install-plugin'));
      await tester.ensureVisible(button);
      var focused = false;
      for (var step = 0; step < 30; step++) {
        await tester.sendKeyEvent(LogicalKeyboardKey.tab);
        await tester.pump();
        if (FocusManager.instance.primaryFocus?.context
                ?.findAncestorWidgetOfExactType<FilledButton>()
                ?.key ==
            const Key('install-plugin')) {
          focused = true;
          break;
        }
      }
      expect(focused, true);
      await tester.sendKeyEvent(LogicalKeyboardKey.enter);
      await tester.pumpAndSettle();
      expect(bridge.installed, true);
      expect(bridge.enabled, false);
      await tap(tester, find.byKey(const Key('toggle-plugin')));
      expect(bridge.enabled, true);
      expect(
        bridge.calls
            .where((c) => (c['request'] as Map)['action'] == 'install')
            .length,
        2,
      );
      expect(tester.takeException(), isNull);
    },
  );
  testWidgets(
    'pending acquisition has reachable Cancel and retains its source',
    (tester) async {
      viewport(tester, const Size(390, 740));
      final bridge = PluginBridge()..pending = true;
      final key = GlobalKey();
      await show(tester, bridge, key: key);
      await tap(tester, find.byKey(const Key('add-plugin')));
      await tester.enterText(
        find.byKey(const Key('plugin-location')),
        'C:/public/plugin.zip',
      );
      final inspect = find.byKey(const Key('inspect-plugin'));
      await tester.scrollUntilVisible(
        inspect,
        160,
        scrollable: find
            .descendant(
              of: find.byKey(const Key('plugins-scroll')),
              matching: find.byType(Scrollable),
            )
            .first,
      );
      await tester.tap(inspect);
      await tester.pump();
      await tester.pump(const Duration(milliseconds: 200));
      final cancel = find.byKey(const Key('cancel-plugin-inspection'));
      await tester.ensureVisible(cancel);
      await tester.pump();
      await tester.tap(cancel);
      await tester.pump(const Duration(milliseconds: 250));
      await tester.pumpAndSettle();
      expect(bridge.canceled, true);
      expect(find.textContaining('Inspection canceled.'), findsOneWidget);
      expect(
        tester
            .widget<TextField>(find.byKey(const Key('plugin-location')))
            .controller!
            .text,
        'C:/public/plugin.zip',
      );
      expect(bridge.installed, false);
      expect(tester.takeException(), isNull);
    },
  );
  for (final dark in [false, true]) {
    for (final compact in [false, true]) {
      testWidgets(
        'plugin management renders ${dark ? 'dark' : 'light'} ${compact ? 'compact' : 'wide'}',
        (tester) async {
          viewport(
            tester,
            compact ? const Size(390, 740) : const Size(800, 850),
          );
          final bridge = PluginBridge()..installed = true;
          final key = GlobalKey();
          await show(tester, bridge, key: key, dark: dark);
          final label =
              '${dark ? 'dark' : 'light'}-${compact ? 'compact' : 'wide'}';
          await capture(tester, key, 'hc02-plugins-list-$label');
          await tap(tester, find.text('example'));
          await capture(tester, key, 'hc02-plugins-details-$label');
          await tap(tester, find.text('Back'));
          await tap(tester, find.byKey(const Key('add-plugin')));
          await capture(tester, key, 'hc02-plugins-install-$label');
          bridge.needsBuild = true;
          await tap(tester, find.text('Choose archive'));
          await tap(tester, find.byKey(const Key('inspect-plugin')));
          expect(find.text('Build required'), findsOneWidget);
          await capture(tester, key, 'hc02-plugins-build-$label');
          expect(tester.takeException(), isNull);
        },
      );
    }
  }
}
