import 'dart:async';
import 'dart:convert';

import 'package:file_selector/file_selector.dart';
import 'package:flutter/material.dart';

import 'app_dropdown.dart';
import 'bridge.dart';
import 'channel_connector.dart';
import 'inspector.dart';
import 'form_field_layout.dart';
import 'web_panel.dart';

class PluginBundles extends StatefulWidget {
  final ChatBridge bridge;
  final String session;
  final bool hasProject;
  final Future<String?> Function(bool directory)? chooseSource;
  const PluginBundles({
    super.key,
    required this.bridge,
    this.session = '',
    this.hasProject = false,
    this.chooseSource,
  });
  @override
  State<PluginBundles> createState() => _PluginBundlesState();
}

class _PluginBundlesState extends State<PluginBundles> {
  final location = TextEditingController();
  final revision = TextEditingController();
  final digest = TextEditingController();
  final subdirectory = TextEditingController();
  final packageName = TextEditingController();
  final scroll = ScrollController();
  late String scope = widget.hasProject ? 'project' : 'global';
  String ecosystem = 'codex', kind = 'archive';
  String? error, notice, job;
  bool busy = false, importing = false;
  Map? catalog, selected, review, progress, updating;
  bool building = false, reviewingRecovery = false;
  int recoveryLimit = 12;
  Timer? serviceRefresh;
  Map? get buildPlan => review?['buildPlan'] as Map?;
  bool get needsBuild => buildPlan != null && review?['built'] == null;
  List get plugins => catalog?['plugins'] as List? ?? [];
  Map? get installation => selected?['installation'] as Map?;
  List get versions => installation?['versions'] as List? ?? [];
  Map? get current =>
      versions
              .where(
                (v) => v['snapshot']['digest'] == installation?['activeDigest'],
              )
              .firstOrNull
          as Map? ??
      versions.lastOrNull as Map?;

  Future<dynamic> call(
    String action, [
    Map<String, dynamic> fields = const {},
  ]) => widget.bridge.call({
    'command': 'pluginBundles',
    'session': widget.session,
    'scope': scope,
    'request': {'action': action, ...fields},
  });

  @override
  void initState() {
    super.initState();
    act(load);
  }

  @override
  void dispose() {
    serviceRefresh?.cancel();
    final pending = job;
    if (pending != null) {
      call('cancel', {'id': pending}).catchError((_) => null);
    }
    for (final field in [
      location,
      revision,
      digest,
      subdirectory,
      packageName,
    ]) {
      field.dispose();
    }
    scroll.dispose();
    super.dispose();
  }

  void top() => WidgetsBinding.instance.addPostFrameCallback((_) {
    if (mounted && scroll.hasClients) scroll.jumpTo(0);
  });
  Future<void> act(Future<void> Function() action) async {
    if (busy) return;
    setState(() {
      busy = true;
      error = null;
    });
    try {
      await action();
    } catch (e) {
      if (mounted) {
        setState(() => error = e.toString());
        top();
      }
    } finally {
      if (mounted) setState(() => busy = false);
    }
  }

  Future<void> load() async {
    final result = await call('list') as Map;
    if (!mounted) return;
    setState(() {
      catalog = result;
      if (selected != null) {
        selected =
            plugins
                    .where(
                      (p) => p['installation']['id'] == installation?['id'],
                    )
                    .firstOrNull
                as Map?;
      }
    });
  }

  Future<void> choose() async {
    final path = widget.chooseSource != null
        ? await widget.chooseSource!(kind == 'directory')
        : kind == 'directory'
        ? await getDirectoryPath()
        : (await openFile(
            acceptedTypeGroups: [
              const XTypeGroup(
                label: 'Plugin archive',
                extensions: ['zip', 'gz', 'tgz'],
              ),
            ],
          ))?.path;
    if (mounted && path != null) {
      setState(() {
        location.text = path;
        review = null;
      });
    }
  }

  Map<String, dynamic> source() => {
    'kind': kind,
    if (kind == 'archive' || kind == 'directory') 'path': location.text.trim(),
    if (kind == 'repository') 'repository': location.text.trim(),
    if (kind == 'package') ...{
      'url': location.text.trim(),
      'name': packageName.text.trim(),
      'version': revision.text.trim(),
    },
    if (kind == 'repository') 'revision': revision.text.trim(),
    if (kind != 'directory')
      'digest': digest.text.trim().isEmpty ? null : digest.text.trim(),
    if (kind == 'archive' || kind == 'repository')
      'subdirectory': subdirectory.text.trim().isEmpty
          ? null
          : subdirectory.text.trim(),
  };
  Future<void> inspect() async {
    if (location.text.trim().isEmpty) {
      throw StateError('Choose a plugin source first.');
    }
    if ((kind == 'repository' || kind == 'package') &&
        (digest.text.trim().isEmpty || revision.text.trim().isEmpty)) {
      throw StateError(
        'Enter an exact revision or version and its SHA-256 digest.',
      );
    }
    setState(() {
      review = null;
      notice = null;
      progress = null;
    });
    final started = await call('inspect', {
      'ecosystem': ecosystem,
      'source': source(),
    }) as Map;
    await waitForReview(started['id'] as String);
  }

  Future<void> waitForReview(String id) async {
    if (!mounted) return;
    setState(() => job = id);
    try {
      while (mounted) {
        final result = await call('poll', {'id': job}) as Map;
        if (!mounted) return;
        setState(() {
          progress = result['progress'] as Map?;
        });
        if (result['running'] != true) {
          job = null;
          if (result['error'] != null) {
            throw StateError(result['error'].toString());
          }
          setState(() {
            review = result['review'] as Map?;
          });
          top();
          return;
        }
        await Future<void>.delayed(const Duration(milliseconds: 200));
      }
    } finally {
      if (mounted) job = null;
    }
  }

  Map<String, dynamic> reviewedTarget() => {
    'token': review!['token'],
    'installation': updating?['installation']['id'],
    'expected': updating?['installation']['revision'],
  };

  Future<void> buildPlugin() async {
    setState(() {
      building = true;
      progress = null;
    });
    try {
      final started = await call('build', reviewedTarget()) as Map;
      await waitForReview(started['id'] as String);
    } finally {
      if (mounted) {
        setState(() => building = false);
        await load();
      }
    }
  }

  Future<void> install() async {
    final result = await call('install', reviewedTarget()) as Map;
    if (!mounted) return;
    setState(() {
      selected = result;
      review = null;
      importing = false;
      updating = null;
      notice = 'Installed. Enable a version when ready.';
    });
    await load();
  }

  Future<void> activateVersion(Map version, bool enabled) async {
    final result = await call('activate', {
      'id': installation!['id'],
      'revision': installation!['revision'],
      'digest': version['snapshot']['digest'],
      'enabled': enabled,
    }) as Map;
    if (mounted) {
      setState(() {
        selected = result;
        notice = enabled
            ? 'Enabled for future messages.'
            : 'Disabled for future messages.';
      });
    }
    await load();
  }

  Future<void> changeServices(bool start) async {
    if (start) {
      final confirmed = await showDialog<bool>(
        context: context,
        builder: (context) => AlertDialog(
          title: const Text('Start plugin services in this chat?'),
          content: const Text(
            'The plugin can run code with your Windows account and submit messages to this chat.',
          ),
          actions: [
            TextButton(
              onPressed: () => Navigator.pop(context, false),
              child: const Text('Cancel'),
            ),
            FilledButton(
              onPressed: () => Navigator.pop(context, true),
              child: const Text('Start services'),
            ),
          ],
        ),
      );
      if (confirmed != true || !mounted) return;
    }
    await call(start ? 'startServices' : 'stopServices', {
      'id': installation!['id'],
      'revision': installation!['revision'],
    });
    await load();
    serviceRefresh?.cancel();
    if (start && mounted) {
      final id = installation?['id'];
      final rev = installation?['revision'];
      final activeScope = scope;
      bool refreshing = false;
      bool current() =>
          mounted &&
          activeScope == scope &&
          id == installation?['id'] &&
          rev == installation?['revision'];
      serviceRefresh = Timer.periodic(const Duration(seconds: 1), (
        timer,
      ) async {
        final status = (selected?['services'] as Map?)?['state'];
        if (!current() || (status != 'starting' && status != 'running')) {
          timer.cancel();
        } else if (!busy && !refreshing) {
          refreshing = true;
          try {
            final remote = await call('serviceStatus', {
              'id': id,
              'revision': rev,
            });
            if (timer.isActive && current()) {
              setState(() => selected = {...selected!, 'services': remote});
            }
          } catch (e) {
            timer.cancel();
            if (current()) setState(() => error = e.toString());
          } finally {
            refreshing = false;
          }
        }
      });
    }
  }

  Future<void> mutate(
    String action, [
    Map<String, dynamic> extra = const {},
  ]) async {
    final result = await call(action, {
      'id': installation!['id'],
      'revision': installation!['revision'],
      ...extra,
    }) as Map;
    if (!mounted) return;
    setState(() {
      if (action == 'remove') {
        selected = null;
      } else {
        selected = result['plugin'] as Map? ?? result;
      }
      notice = (result['warnings'] as List? ?? []).join('\n');
      if (notice!.isEmpty) {
        notice = action == 'remove'
            ? 'Plugin removed.'
            : 'Saved for future messages.';
      }
    });
    await load();
  }

  Future<void> remove() async {
    final confirmed = await showDialog<bool>(
      context: context,
      builder: (context) => AlertDialog(
        title: const Text('Remove this plugin?'),
        content: Text(
          selected?['hasDshServices'] == true
              ? 'Running plugin services will stop. Saved chat history stays available.'
              : 'Active runs and other installations keep their resources. Changed files are preserved.',
        ),
        actions: [
          TextButton(
            onPressed: () => Navigator.pop(context, false),
            child: const Text('Keep'),
          ),
          FilledButton(
            onPressed: () => Navigator.pop(context, true),
            child: const Text('Remove'),
          ),
        ],
      ),
    );
    if (confirmed == true) await mutate('remove');
  }

  Widget details(String title, List<Widget> children) => ExpansionTile(
    title: Text(title),
    maintainState: true,
    expandedCrossAxisAlignment: CrossAxisAlignment.stretch,
    childrenPadding: const EdgeInsets.fromLTRB(16, 0, 16, 12),
    children: children,
  );
  Widget field(
    String label,
    TextEditingController controller,
    String key, {
    String? hint,
  }) => Padding(
    padding: const EdgeInsets.only(bottom: 12),
    child: FieldLabel(
      label: label,
      child: TextField(
        key: Key(key),
        controller: controller,
        enabled: !busy,
        decoration: InputDecoration(hintText: hint),
        onChanged: (_) => setState(() => review = null),
      ),
    ),
  );
  Widget select(
    String label,
    String value,
    Map<String, String> choices,
    ValueChanged<String> change,
  ) => Padding(
    padding: const EdgeInsets.only(bottom: 12),
    child: FieldLabel(
      label: label,
      child: AppDropdown<String>(
        key: Key('plugin-$label'),
        initialValue: value,
        items: [
          for (final entry in choices.entries)
            DropdownMenuItem(value: entry.key, child: Text(entry.value)),
        ],
        onChanged: busy
            ? null
            : (value) {
                if (value != null) {
                  setState(() {
                    change(value);
                    review = null;
                  });
                }
              },
      ),
    ),
  );
  List<Widget> capabilities(Map manifest) => [
    for (final component in manifest['components'] as List? ?? [])
      ListTile(
        contentPadding: EdgeInsets.zero,
        title: Text('${component['name']} · ${component['support']}'),
        subtitle: (component['reason'] as String? ?? '').isEmpty
            ? null
            : Text(component['reason'] as String),
      ),
  ];
  List<Widget> form() => [
    Text(
      updating == null
          ? 'Install a plugin'
          : 'Update ${updating!['installation']['namespace']}',
      style: Theme.of(context).textTheme.titleMedium,
    ),
    const SizedBox(height: 16),
    if (review != null) ...[
      Text(
        '${review!['snapshot']['manifest']['name']} · ${review!['snapshot']['manifest']['version']}',
        style: Theme.of(context).textTheme.titleMedium,
      ),
      Text(
        '${(review!['snapshot']['manifest']['skills'] as List).length} skills',
      ),
      if (review!['buildProblem'] case final String problem)
        Text(
          problem,
          style: TextStyle(color: Theme.of(context).colorScheme.error),
        ),
      if (needsBuild) ...[
        const SizedBox(height: 12),
        Text('Build required', style: Theme.of(context).textTheme.titleSmall),
        Text(
          'Run ${buildPlan!['script']} in an isolated copy. '
          'Network access is disabled. The command can run for up to '
          '${buildPlan!['timeoutSeconds']} seconds.',
        ),
        details('Build details', [
          SelectableText('Node executable\n${buildPlan!['runtime']}'),
          SelectableText('Expected output\n${buildPlan!['output']}'),
          SelectableText(
            'Reviewed source SHA-256\n${buildPlan!['inputDigest']}',
          ),
          SelectableText(
            'Node executable SHA-256\n${buildPlan!['runtimeDigest']}',
          ),
        ]),
      ],
      if (review!['built'] != null) const Text('Build output verified'),
      ...capabilities(review!['snapshot']['manifest'] as Map),
      details('Source and resources', [
        SelectableText(const JsonEncoder.withIndent('  ').convert(review)),
      ]),
      const SizedBox(height: 12),
    ],
    select('Ecosystem', ecosystem, {
      'codex': 'Codex',
      'dsh': 'DeepSeek Harness',
    }, (v) => ecosystem = v),
    select('Source', kind, {
      'archive': 'Archive',
      'directory': 'Folder',
      'repository': 'GitHub repository',
      'package': 'Package archive URL',
    }, (v) => kind = v),
    field(
      kind == 'repository'
          ? 'Repository'
          : kind == 'package'
          ? 'Archive URL'
          : 'Path',
      location,
      'plugin-location',
    ),
    if (kind == 'archive' || kind == 'directory')
      Align(
        alignment: Alignment.centerLeft,
        child: TextButton.icon(
          onPressed: busy ? null : () => act(choose),
          icon: const Icon(Icons.folder_open_outlined),
          label: Text(kind == 'directory' ? 'Choose folder' : 'Choose archive'),
        ),
      ),
    if (kind == 'package')
      field('Package name', packageName, 'plugin-package-name'),
    if (kind == 'repository' || kind == 'package')
      field(
        kind == 'repository' ? 'Commit' : 'Exact version',
        revision,
        'plugin-revision',
      ),
    if (kind == 'repository' || kind == 'package')
      field('SHA-256', digest, 'plugin-digest'),
    if (kind == 'archive' || kind == 'repository')
      details('Advanced source options', [
        if (kind == 'archive')
          field('SHA-256 (optional)', digest, 'plugin-digest'),
        field('Subdirectory (optional)', subdirectory, 'plugin-subdirectory'),
      ]),
    if (building)
      const Text('Building plugin...')
    else if (progress != null && progress!['bytes'] != null)
      Text('${progress!['phase']} ? ${progress!['bytes']} bytes'),
    const SizedBox(height: 12),
  ];
  Widget formActions() => Wrap(
    spacing: 8,
    runSpacing: 8,
    children: [
      if (review == null)
        FilledButton(
          key: const Key('inspect-plugin'),
          onPressed: busy ? null : () => act(inspect),
          child: const Text('Inspect'),
        )
      else if (needsBuild)
        FilledButton(
          key: const Key('build-plugin'),
          onPressed: busy ? null : () => act(buildPlugin),
          child: const Text('Run build'),
        )
      else if (review?['buildProblem'] == null)
        FilledButton(
          key: const Key('install-plugin'),
          onPressed: busy ? null : () => act(install),
          child: const Text('Install'),
        ),
      if (job != null)
        TextButton(
          key: const Key('cancel-plugin-inspection'),
          onPressed: () => call('cancel', {'id': job}).catchError((e) {
            if (mounted) setState(() => error = e.toString());
          }),
          child: Text(building ? 'Cancel build' : 'Cancel inspection'),
        ),
      TextButton(
        onPressed: busy
            ? null
            : () => setState(() {
                importing = false;
                review = null;
                updating = null;
              }),
        child: const Text('Back'),
      ),
    ],
  );
  List<Widget> selectedBody() {
    final manifest = current!['snapshot']['manifest'] as Map;
    final disabled = installation!['disabledSkills'] as List? ?? [];
    final services = selected!['services'] as Map?;
    final runningServices = [
      'starting',
      'running',
    ].contains(services?['state']);
    return [
      Text(
        installation!['namespace'] as String,
        style: Theme.of(context).textTheme.titleMedium,
      ),
      const SizedBox(height: 4),
      Text(
        '${selected!['status']} · ${manifest['version']} · Unverified workflows',
      ),
      const SizedBox(height: 12),
      Wrap(
        spacing: 8,
        runSpacing: 8,
        children: [
          FilledButton(
            key: const Key('toggle-plugin'),
            onPressed: busy
                ? null
                : () => act(
                    () => activateVersion(
                      current!,
                      installation!['enabled'] != true,
                    ),
                  ),
            child: Text(
              installation!['enabled'] == true ? 'Disable' : 'Enable',
            ),
          ),
          if (selected!['hasDshServices'] == true && services != null)
            OutlinedButton(
              onPressed: busy || installation!['enabled'] != true
                  ? null
                  : () => act(() => changeServices(!runningServices)),
              child: Text(runningServices ? 'Stop services' : 'Start services'),
            ),
          if (selected!['webPanel'] == true && widget.session.isNotEmpty)
            OutlinedButton(
              onPressed: busy
                  ? null
                  : () => act(
                      () => showBoundWebPanel(
                        context,
                        bridge: widget.bridge,
                        session: widget.session,
                        title:
                            '${installation!['namespace']} ${manifest['version']}',
                        request: {
                          'action': 'openSlot',
                          'installation': installation!['id'],
                          'revision': installation!['revision'],
                        },
                      ),
                    ),
              child: const Text('Open plugin panel'),
            ),
          TextButton(
            onPressed: busy
                ? null
                : () => setState(() {
                    updating = selected;
                    importing = true;
                    review = null;
                    ecosystem = installation!['ecosystem'] as String;
                  }),
            child: const Text('Update'),
          ),
          TextButton(
            onPressed: busy ? null : () => act(remove),
            child: const Text('Remove'),
          ),
          TextButton(
            onPressed: busy ? null : () => setState(() => selected = null),
            child: const Text('Back'),
          ),
        ],
      ),
      if (services?['state'] == 'starting') const Text('Starting services…'),
      if (services?['error'] case final String message) Text(message),
      if (scope == 'global' &&
          installation!['namespace'] == '@xmanrui/dsh-im' &&
          manifest['version'] == '5.7.0' &&
          installation!['enabled'] == true)
        ChannelConnector(
          key: ValueKey(
            [installation!['id'], installation!['revision']].join(':'),
          ),
          bridge: widget.bridge,
          installation: installation!['id'] as String,
          revision: installation!['revision'] as int,
          serviceRunning: runningServices,
          onChanged: () => act(load),
        ),
      const SizedBox(height: 12),
      details('Skills', [
        for (final skill in manifest['skills'] as List? ?? [])
          SwitchListTile(
            contentPadding: EdgeInsets.zero,
            title: Text(skill['name'] as String),
            subtitle: Text(skill['description'] as String),
            value: !disabled.contains(skill['name']),
            onChanged: busy
                ? null
                : (enabled) => act(
                    () => mutate('setSkill', {
                      'name': skill['name'],
                      'enabled': enabled,
                    }),
                  ),
          ),
      ]),
      if ((manifest['components'] as List? ?? []).isNotEmpty)
        details('Capabilities', capabilities(manifest)),
      details('Versions', [
        for (final version in versions)
          ListTile(
            contentPadding: EdgeInsets.zero,
            title: Text(version['snapshot']['manifest']['version'] as String),
            subtitle: Text(
              version['snapshot']['digest'] == installation!['activeDigest']
                  ? 'Selected'
                  : 'Installed',
            ),
            trailing: Wrap(
              children: [
                TextButton(
                  onPressed: busy
                      ? null
                      : () => act(() => activateVersion(version as Map, true)),
                  child: const Text('Use'),
                ),
                if (version['snapshot']['digest'] !=
                    installation!['activeDigest'])
                  IconButton(
                    tooltip: 'Remove version',
                    onPressed: busy
                        ? null
                        : () => act(
                            () => mutate('forgetVersion', {
                              'digest': version['snapshot']['digest'],
                            }),
                          ),
                    icon: const Icon(Icons.delete_outline),
                  ),
              ],
            ),
          ),
      ]),
      details('Source and resources', [
        SelectableText(const JsonEncoder.withIndent('  ').convert(current)),
      ]),
    ];
  }

  Future<void> confirmRecovery(
    String action,
    Map<String, dynamic> fields,
    String title,
  ) async {
    final result = await call(action, fields) as Map;
    if (!mounted) return;
    final status = result['status'] as Map?;
    final inventory = result['inventory'] as Map;
    final files = inventory['files'] as List;
    final count = files.length;
    setState(() => reviewingRecovery = true);
    final confirmed = await showDialog<bool>(
      context: context,
      builder: (context) => AlertDialog(
        title: Text(title),
        content: SingleChildScrollView(
          child: Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              if (status?['phase'] case final String phase)
                Text('Status: $phase'),
              if (status?['error'] case final String error) Text(error),
              Text('$count ${count == 1 ? 'file' : 'files'}'),
              const SizedBox(height: 8),
              SelectableText(result['path'] as String),
              if (files.isNotEmpty)
                details('Files', [
                  for (final file in files.take(20))
                    SelectableText(file['path'] as String),
                  if (count > 20) Text('and ${count - 20} more'),
                ]),
            ],
          ),
        ),
        actions: [
          TextButton(
            onPressed: () => Navigator.pop(context, false),
            child: const Text('Close'),
          ),
          TextButton(
            key: const Key('remove-plugin-recovery'),
            onPressed: () => Navigator.pop(context, true),
            child: const Text('Remove files'),
          ),
        ],
      ),
    );
    if (!mounted) return;
    setState(() => reviewingRecovery = false);
    if (confirmed != true) return;
    await call('removeRecovery', {'token': result['token']});
    await load();
    if (mounted) setState(() => notice = 'Retained files removed.');
  }

  List<Widget> recoveryOptions() {
    final stages = catalog?['recovery'] as List? ?? [];
    final unused = catalog?['unused'] as List? ?? [];
    if (stages.isEmpty && unused.isEmpty) return [];
    final visibleStages = stages.take(recoveryLimit).toList();
    return [
      details('Recovery', [
        for (final stage in visibleStages)
          ListTile(
            contentPadding: EdgeInsets.zero,
            title: Text(
              (stage as String).startsWith('build-')
                  ? 'Build attempt'
                  : 'Installation attempt',
            ),
            subtitle: Text(stage, maxLines: 1, overflow: TextOverflow.ellipsis),
            onTap: busy
                ? null
                : () => act(
                    () => confirmRecovery('recovery', {
                      'stage': stage,
                    }, 'Installation attempt'),
                  ),
          ),
        for (final resource in unused.take(
          recoveryLimit - visibleStages.length,
        ))
          ListTile(
            contentPadding: EdgeInsets.zero,
            title: Text(
              resource['kind'] == 'archive'
                  ? 'Unused source archive'
                  : 'Unused plugin files',
            ),
            subtitle: Text(
              resource['digest'] as String,
              maxLines: 1,
              overflow: TextOverflow.ellipsis,
            ),
            onTap: busy
                ? null
                : () => act(
                    () => confirmRecovery('reviewUnused', {
                      'kind': resource['kind'],
                      'digest': resource['digest'],
                    }, 'Unused plugin data'),
                  ),
          ),
        if (stages.length + unused.length > recoveryLimit)
          Align(
            alignment: Alignment.centerLeft,
            child: TextButton(
              onPressed: busy
                  ? null
                  : () => setState(() => recoveryLimit += 12),
              child: const Text('Show more'),
            ),
          ),
      ]),
    ];
  }

  @override
  Widget build(BuildContext context) => PopScope(
    canPop: !busy,
    child: InspectorFrame(
      title: 'Plugins',
      subtitle: 'Install bundles; enable their supported capabilities for future messages',
      canClose: !busy,
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          if (busy && !reviewingRecovery)
            const LinearProgressIndicator(minHeight: 2),
          Padding(
            padding: const EdgeInsets.fromLTRB(20, 8, 20, 0),
            child: SegmentedButton<String>(
              segments: [
                ButtonSegment(
                  value: 'project',
                  label: const Text('This project'),
                  enabled: widget.hasProject,
                ),
                const ButtonSegment(
                  value: 'global',
                  label: Text('All projects'),
                ),
              ],
              selected: {scope},
              onSelectionChanged: busy
                  ? null
                  : (values) => act(() async {
                      setState(() {
                        scope = values.single;
                        selected = null;
                        updating = null;
                        review = null;
                        catalog = null;
                      });
                      await load();
                    }),
            ),
          ),
          Expanded(
            child: ListView(
              key: const Key('plugins-scroll'),
              controller: scroll,
              padding: const EdgeInsets.all(20),
              children: [
                if (error != null)
                  Padding(
                    padding: const EdgeInsets.only(bottom: 12),
                    child: SelectableText(
                      error!,
                      style: TextStyle(
                        color: Theme.of(context).colorScheme.error,
                      ),
                    ),
                  ),
                if (notice?.isNotEmpty == true)
                  Padding(
                    padding: const EdgeInsets.only(bottom: 12),
                    child: SelectableText(notice!),
                  ),
                if (importing)
                  ...form()
                else if (installation != null)
                  ...selectedBody()
                else ...[
                  Align(
                    alignment: Alignment.centerLeft,
                    child: FilledButton.icon(
                      key: const Key('add-plugin'),
                      onPressed: busy
                          ? null
                          : () => setState(() {
                              importing = true;
                              review = null;
                              notice = null;
                            }),
                      icon: const Icon(Icons.add),
                      label: const Text('Install plugin'),
                    ),
                  ),
                  const SizedBox(height: 16),
                  if (plugins.isEmpty && !busy)
                    const Text('No plugins installed here.'),
                  for (final plugin in plugins)
                    ListTile(
                      contentPadding: EdgeInsets.zero,
                      title: Text(
                        plugin['installation']['namespace'] as String,
                      ),
                      subtitle: Text(
                        '${plugin['status']} · Unverified workflows',
                      ),
                      trailing: const Icon(Icons.chevron_right),
                      onTap: busy
                          ? null
                          : () => setState(() {
                              selected = plugin as Map;
                              notice = null;
                            }),
                    ),
                ],
                ...recoveryOptions(),
              ],
            ),
          ),
          if (importing)
            Padding(
              padding: const EdgeInsets.fromLTRB(20, 8, 20, 16),
              child: formActions(),
            ),
        ],
      ),
    ),
  );
}
