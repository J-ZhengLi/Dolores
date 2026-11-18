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
  int revision = 1;
  Map<String, dynamic> view() => {
    'status': enabled ? 'active' : 'installed',
    'installation': {
      'id': 'plugin',
      'namespace': 'example',
      'ecosystem': 'codex',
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
        };
      case 'inspect':
        return {'id': 'inspection', 'running': true};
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
          expect(tester.takeException(), isNull);
        },
      );
    }
  }
}
