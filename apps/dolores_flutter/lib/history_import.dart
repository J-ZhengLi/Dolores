import 'dart:convert';

import 'package:file_selector/file_selector.dart';
import 'package:flutter/material.dart';

import 'chat.dart';
import 'settings_frame.dart';

Future<String?> showHistoryImports(BuildContext context, ChatController chat) =>
    showDialog<String>(
      context: context,
      barrierDismissible: false,
      builder: (_) => HistoryImports(chat: chat),
    );

class HistoryImports extends StatefulWidget {
  final ChatController chat;
  final Future<String?> Function(String format)? chooseSource;
  const HistoryImports({super.key, required this.chat, this.chooseSource});

  @override
  State<HistoryImports> createState() => _HistoryImportsState();
}

class _HistoryImportsState extends State<HistoryImports> {
  final search = TextEditingController();
  final port = TextEditingController();
  List<Map<String, dynamic>> archives = [], threads = [], records = [];
  final recordPages = <int?>[null];
  Map<String, dynamic>? archive, preview;
  Map<String, dynamic>? selectedThread;
  String? captureId;
  String? stream, project, threadCursor, error, notice;
  int? archiveCursor, after, first, through;
  bool busy = false, choosingServer = false, archived = false;
  bool pausing = false;

  Future<dynamic> call(Map<String, dynamic> request) =>
      widget.chat.bridge.call({'command': 'historyImport', 'request': request});

  @override
  void initState() {
    super.initState();
    run(loadArchives);
  }

  @override
  void dispose() {
    search.dispose();
    port.dispose();
    super.dispose();
  }

  Future<void> run(Future<void> Function() operation) async {
    if (busy) return;
    setState(() {
      busy = true;
      error = null;
      notice = null;
    });
    try {
      await operation();
    } catch (failure) {
      error = '$failure';
    } finally {
      if (mounted) setState(() => busy = false);
    }
  }

  List<Map<String, dynamic>> rows(dynamic value) => (value as List)
      .map((row) => Map<String, dynamic>.from(row as Map))
      .toList();
  String count(int value, String noun) =>
      '$value $noun${value == 1 ? '' : 's'}';

  Future<void> loadArchives({bool more = false}) async {
    final page = await call({
      'action': 'search',
      'query': {'text': search.text, 'before': more ? archiveCursor : null},
    }) as Map;
    archives = [if (more) ...archives, ...rows(page['items'])];
    archiveCursor = page['nextBefore'] as int?;
  }

  Future<void> chooseFile(String format) async {
    final path = widget.chooseSource != null
        ? await widget.chooseSource!(format)
        : (await openFile(
            acceptedTypeGroups: [
              XTypeGroup(
                label: format == 'dsh-zip'
                    ? 'DSH session ZIP'
                    : 'Codex rollout',
                extensions: [format == 'dsh-zip' ? 'zip' : 'jsonl'],
              ),
            ],
          ))?.path;
    if (path == null || !mounted) return;
    await open(await call({'action': 'stage', 'format': format, 'path': path}));
  }

  Future<void> open(dynamic value) async {
    if (value is! Map) {
      throw StateError('This history snapshot is unavailable.');
    }
    archive = Map<String, dynamic>.from(value);
    preview = null;
    project = null;
    stream = archive!['sourceSession'] as String?;
    records = [];
    recordPages
      ..clear()
      ..add(null);
    first = through = after = null;
    if (archive!['published'] == true) await loadRecords();
  }

  Future<void> loadRecords({bool more = false, bool previous = false}) async {
    final cursor = more
        ? after
        : previous
        ? recordPages[recordPages.length - 2]
        : recordPages.last;
    final page = await call({
      'action': 'items',
      'id': archive!['id'],
      'stream': stream,
      'after': cursor,
    }) as Map;
    if (more) recordPages.add(cursor);
    if (previous) recordPages.removeLast();
    records = rows(page['items']);
    after = page['nextAfter'] as int?;
    if (records.isNotEmpty && first == null) {
      first = records.first['position'] as int;
      through = records.last['position'] as int;
    }
  }

  int get sourcePort {
    final value = int.tryParse(port.text.trim());
    if (value == null || value < 1 || value > 65535) {
      throw StateError('Enter the port of your local Codex app-server.');
    }
    return value;
  }

  Future<void> browseThreads({bool more = false}) async {
    final page = await call({
      'action': 'codexThreads',
      'port': sourcePort,
      'archived': archived,
      'cursor': more ? threadCursor : null,
    }) as Map;
    threads = [if (more) ...threads, ...rows(page['items'])];
    threadCursor = page['nextCursor'] as String?;
  }

  Future<void> capture(
    Map<String, dynamic> thread, {
    bool restart = false,
  }) async {
    selectedThread = thread;
    final started = await call({
      'action': 'stageCodexThread',
      'port': sourcePort,
      'thread': thread['id'],
      'restart': restart,
    }) as Map;
    if (!mounted) return;
    setState(() {
      captureId = started['id'] as String;
      pausing = false;
    });
    try {
      var view = started;
      while (view['state'] == 'running' || view['state'] == 'pausing') {
        await Future<void>.delayed(const Duration(milliseconds: 120));
        if (!mounted) return;
        view = await call({'action': 'pollCapture', 'id': captureId}) as Map;
      }
      if (view['state'] == 'ready') {
        selectedThread = null;
        await open(view['batch']);
      } else if (view['state'] == 'paused') {
        notice = 'Capture paused. Resume the selected thread when ready.';
      } else {
        throw StateError(
          view['error'] as String? ?? 'The Codex capture did not finish.',
        );
      }
    } finally {
      captureId = null;
      pausing = false;
    }
  }

  Future<void> pauseCapture() async {
    final id = captureId;
    if (id == null || pausing) return;
    setState(() => pausing = true);
    try {
      await call({'action': 'pauseCapture', 'id': id});
    } catch (failure) {
      if (mounted) {
        setState(() {
          error = '$failure';
          pausing = false;
        });
      }
    }
  }

  Future<void> publish() async {
    await open(await call({'action': 'publish', 'id': archive!['id']}));
  }

  Future<void> remove() async {
    final confirmed = await showDialog<bool>(
      context: context,
      builder: (context) => AlertDialog(
        title: const Text('Remove imported history?'),
        content: const Text(
          'This removes the saved copy from Dolores. Your original export stays in its folder.',
        ),
        actions: [
          TextButton(
            onPressed: () => Navigator.pop(context, false),
            child: const Text('Cancel'),
          ),
          FilledButton(
            onPressed: () => Navigator.pop(context, true),
            child: const Text('Remove'),
          ),
        ],
      ),
    );
    if (!mounted || confirmed != true) return;
    await run(() async {
      await call({'action': 'rollback', 'id': archive!['id']});
      archive = null;
      await loadArchives();
    });
  }

  Future<void> export() async {
    final destination = await getSaveLocation(
      suggestedName: 'dolores-history.zip',
      acceptedTypeGroups: [
        const XTypeGroup(label: 'History ZIP', extensions: ['zip']),
      ],
    );
    if (!mounted || destination == null) return;
    await call({
      'action': 'export',
      'id': archive!['id'],
      'path': destination.path,
    });
    notice = 'History saved.';
  }

  Future<void> review() async {
    preview = Map<String, dynamic>.from(
      await call({
        'action': 'previewBranch',
        'range': {
          'batch': archive!['id'],
          'stream': stream,
          'from': first,
          'through': through,
        },
      }) as Map,
    );
  }

  Future<void> continueChat() async {
    final result = await call({
      'action': 'createBranch',
      'preview': preview,
      'kind': project == null ? 'temporary' : 'project',
      'path': project,
      'model': widget.chat.model,
    }) as Map;
    if (mounted) {
      Navigator.of(context).pop((result['session'] as Map)['id'] as String);
    }
  }

  void close() {
    if (!busy) Navigator.of(context).pop();
  }

  @override
  Widget build(BuildContext context) => CloseOnEscape(
    onClose: close,
    child: AlertDialog(
      title: const Text('Imported history'),
      content: SizedBox(
        width: 610,
        child: SingleChildScrollView(
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            mainAxisSize: MainAxisSize.min,
            children: [
              if (busy) const LinearProgressIndicator(),
              if (captureId != null)
                Align(
                  alignment: Alignment.centerLeft,
                  child: TextButton(
                    onPressed: pausing ? null : pauseCapture,
                    child: Text(pausing ? 'Pausing…' : 'Pause capture'),
                  ),
                ),
              if (error != null)
                Padding(
                  padding: const EdgeInsets.symmetric(vertical: 8),
                  child: Text(
                    error!,
                    style: TextStyle(
                      color: Theme.of(context).colorScheme.error,
                    ),
                  ),
                ),
              if (notice != null) Text(notice!),
              if (archive == null)
                ...catalog()
              else if (preview == null)
                ...details()
              else
                ...continuation(),
            ],
          ),
        ),
      ),
      actions: [
        TextButton(onPressed: busy ? null : close, child: const Text('Close')),
      ],
    ),
  );

  List<Widget> catalog() => [
    Wrap(
      spacing: 8,
      runSpacing: 8,
      children: [
        OutlinedButton(
          onPressed: busy ? null : () => run(() => chooseFile('dsh-zip')),
          child: const Text('Choose DSH ZIP'),
        ),
        OutlinedButton(
          onPressed: busy ? null : () => run(() => chooseFile('codex-jsonl')),
          child: const Text('Choose Codex rollout'),
        ),
        TextButton(
          onPressed: busy
              ? null
              : () => setState(() => choosingServer = !choosingServer),
          child: const Text('Local Codex server'),
        ),
      ],
    ),
    if (choosingServer) ...serverOptions(),
    const SizedBox(height: 16),
    TextField(
      controller: search,
      enabled: !busy,
      onChanged: (_) => setState(() => archiveCursor = null),
      onSubmitted: (_) => run(loadArchives),
      decoration: InputDecoration(
        labelText: 'Search imported history',
        suffixIcon: IconButton(
          onPressed: busy ? null : () => run(loadArchives),
          icon: const Icon(Icons.search),
          tooltip: 'Search imports',
        ),
      ),
    ),
    if (archives.isEmpty && !busy)
      const Padding(
        padding: EdgeInsets.only(top: 16),
        child: Text('No matching imports.'),
      ),
    for (final entry in archives)
      ListTile(
        contentPadding: EdgeInsets.zero,
        title: Text('${entry['title']}'),
        subtitle: Text(
          entry['unsupported'] != null
              ? 'Archive only'
              : entry['published'] == true
              ? '${entry['recordCount']} items'
              : 'Ready to review',
        ),
        onTap: busy
            ? null
            : () => run(
                () async =>
                    open(await call({'action': 'inspect', 'id': entry['id']})),
              ),
      ),
    if (archiveCursor != null)
      TextButton(
        onPressed: busy ? null : () => run(() => loadArchives(more: true)),
        child: const Text('More imports'),
      ),
  ];

  List<Widget> serverOptions() => [
    const SizedBox(height: 12),
    TextField(
      controller: port,
      enabled: !busy,
      keyboardType: TextInputType.number,
      decoration: const InputDecoration(
        labelText: 'Local port',
        hintText: '4500',
      ),
      onChanged: (_) => setState(() {
        threads = [];
        threadCursor = null;
        selectedThread = null;
      }),
      onSubmitted: (_) => run(browseThreads),
    ),
    SwitchListTile(
      contentPadding: EdgeInsets.zero,
      title: const Text('Archived threads'),
      value: archived,
      onChanged: busy
          ? null
          : (value) => setState(() {
              archived = value;
              threads = [];
              threadCursor = null;
              selectedThread = null;
            }),
    ),
    TextButton(
      onPressed: busy ? null : () => run(browseThreads),
      child: const Text('List Codex threads'),
    ),
    for (final thread in threads)
      ListTile(
        contentPadding: EdgeInsets.zero,
        title: Text('${thread['title']}'),
        onTap: busy ? null : () => run(() => capture(thread)),
      ),
    if (selectedThread != null && !busy)
      Wrap(
        spacing: 8,
        children: [
          TextButton(
            onPressed: () => run(() => capture(selectedThread!)),
            child: const Text('Resume capture'),
          ),
          TextButton(
            onPressed: () => run(() => capture(selectedThread!, restart: true)),
            child: const Text('Restart capture'),
          ),
        ],
      ),
    if (threadCursor != null)
      TextButton(
        onPressed: busy ? null : () => run(() => browseThreads(more: true)),
        child: const Text('More Codex threads'),
      ),
  ];

  List<Widget> details() {
    final current = archive!;
    final published = current['published'] == true;
    final streams = rows(current['streams']);
    final resources = rows(current['resources']);
    return [
      Text(
        '${current['title']}',
        style: Theme.of(context).textTheme.titleLarge,
      ),
      const SizedBox(height: 4),
      Text(
        '${count(current['recordCount'] as int, 'item')} · ${count(streams.length, 'stream')}',
      ),
      if (current['unsupported'] != null) Text('${current['unsupported']}'),
      for (final warning in current['warnings'] as List) Text('$warning'),
      SettingsDetails(
        title: 'Source details',
        children: [
          Text('${current['format']} · ${current['sourceVersion']}'),
          SelectableText('${current['sourceSession']}'),
          Text('Importer ${current['importerVersion']}'),
          SelectableText('${current['digest']}'),
          if (resources.isNotEmpty)
            Text(
              '${resources.length} resources · ${resources.where((item) => item['availability'] != 'present').length} unavailable',
            ),
          if (resources.isNotEmpty)
            TextButton(
              onPressed: () => showResources(resources),
              child: const Text('Inspect resources'),
            ),
        ],
      ),
      Wrap(
        spacing: 8,
        runSpacing: 8,
        children: [
          TextButton(
            onPressed: busy
                ? null
                : () => run(() async {
                    archive = null;
                    await loadArchives();
                  }),
            child: const Text('Back to imports'),
          ),
          if (!published && current['unsupported'] == null)
            FilledButton(
              onPressed: busy ? null : () => run(publish),
              child: const Text('Publish history'),
            ),
          TextButton(
            onPressed: busy ? null : () => run(export),
            child: const Text('Export ZIP'),
          ),
          TextButton(
            onPressed: busy ? null : remove,
            child: const Text('Remove import'),
          ),
        ],
      ),
      if (published && streams.isNotEmpty) ...[
        const Divider(),
        DropdownButtonFormField<String>(
          key: ValueKey('${current['id']}:$stream'),
          initialValue: stream,
          isExpanded: true,
          decoration: const InputDecoration(labelText: 'Source stream'),
          items: [
            for (final row in streams)
              DropdownMenuItem(
                value: row['id'] as String,
                child: Text(
                  '${row['id']} · ${row['kind']}',
                  overflow: TextOverflow.ellipsis,
                ),
              ),
          ],
          onChanged: busy
              ? null
              : (value) => run(() async {
                  stream = value;
                  records = [];
                  first = through = after = null;
                  recordPages
                    ..clear()
                    ..add(null);
                  await loadRecords();
                }),
        ),
        if (records.isEmpty && !busy)
          TextButton(
            onPressed: () => run(loadRecords),
            child: const Text('Load history'),
          ),
        if (first != null && through != null)
          Wrap(
            spacing: 12,
            crossAxisAlignment: WrapCrossAlignment.center,
            children: [
              Text('Selected items ${first! + 1}–${through! + 1}'),
              FilledButton(
                onPressed: busy || first! > through! ? null : () => run(review),
                child: const Text('Preview continuation'),
              ),
            ],
          ),
        for (final item in records) recordTile(item),
        Wrap(
          children: [
            if (recordPages.length > 1)
              TextButton(
                onPressed: busy
                    ? null
                    : () => run(() => loadRecords(previous: true)),
                child: const Text('Previous page'),
              ),
            if (after != null)
              TextButton(
                onPressed: busy
                    ? null
                    : () => run(() => loadRecords(more: true)),
                child: const Text('Next page'),
              ),
          ],
        ),
      ],
    ];
  }

  void showResources(List<Map<String, dynamic>> resources) {
    showDialog<void>(
      context: context,
      builder: (context) => AlertDialog(
        title: const Text('Source resources'),
        content: SizedBox(
          width: 490,
          height: 290,
          child: ListView.builder(
            itemCount: resources.length,
            itemBuilder: (_, index) => ListTile(
              title: Text(
                '${resources[index]['entry'] ?? resources[index]['id']}',
              ),
              subtitle: Text('${resources[index]['availability']}'),
            ),
          ),
        ),
        actions: [
          TextButton(
            onPressed: () => Navigator.pop(context),
            child: const Text('Close'),
          ),
        ],
      ),
    );
  }

  Widget recordTile(Map<String, dynamic> item) {
    final position = item['position'] as int;
    final record = item['record'] as Map;
    final text = (record['text'] as String?)?.trim();
    return ListTile(
      contentPadding: EdgeInsets.zero,
      title: Text(
        text == null || text.isEmpty ? '${record['kind']}' : text,
        maxLines: 2,
        overflow: TextOverflow.ellipsis,
      ),
      subtitle: Text(
        'Item ${position + 1} · ${record['role'] ?? record['kind']}',
      ),
      onTap: busy
          ? null
          : () => showDialog<void>(
              context: context,
              builder: (context) => AlertDialog(
                title: Text('Original item ${position + 1}'),
                content: SingleChildScrollView(
                  child: SelectableText(
                    const JsonEncoder.withIndent('  ')
                        .convert(record['payload']),
                  ),
                ),
                actions: [
                  TextButton(
                    onPressed: () => Navigator.pop(context),
                    child: const Text('Close'),
                  ),
                ],
              ),
            ),
      trailing: PopupMenuButton<bool>(
        enabled: !busy,
        tooltip: 'Set continuation range',
        onSelected: (start) => setState(() {
          if (start) {
            first = position;
          } else {
            through = position;
          }
        }),
        itemBuilder: (_) => const [
          PopupMenuItem(value: true, child: Text('Set range start')),
          PopupMenuItem(value: false, child: Text('Set range end')),
        ],
      ),
    );
  }

  List<Widget> continuation() {
    final draft = preview!['draft'] as String;
    final chat = widget.chat;
    return [
      Text(
        'Continue with Dolores',
        style: Theme.of(context).textTheme.titleLarge,
      ),
      Text(
        '${count(preview!['included'] as int, 'message')} included · ${count(preview!['omittedEvidence'] as int, 'evidence item')} left in the archive · ${preview!['omittedForSize']} omitted for length',
      ),
      if (draft.isEmpty)
        const Text('Choose a range with visible user or assistant messages.')
      else
        SettingsDetails(
          title: 'Review draft',
          children: [SelectableText(draft)],
        ),
      Text(project ?? 'Temporary workspace'),
      Wrap(
        spacing: 8,
        children: [
          TextButton(
            onPressed: busy ? null : () => setState(() => project = null),
            child: const Text('Use temporary folder'),
          ),
          TextButton(
            onPressed: busy
                ? null
                : () => run(() async {
                    final chosen = await getDirectoryPath();
                    if (chosen != null) project = chosen;
                  }),
            child: const Text('Choose project folder'),
          ),
        ],
      ),
      if (chat.enabledModels.isNotEmpty)
        DropdownButtonFormField<String>(
          key: ValueKey(chat.model),
          initialValue: chat.enabledModels.contains(chat.model)
              ? chat.model
              : null,
          isExpanded: true,
          decoration: const InputDecoration(labelText: 'Dolores model'),
          items: [
            for (final model in chat.enabledModels)
              DropdownMenuItem(
                value: model,
                child: Text(model, overflow: TextOverflow.ellipsis),
              ),
          ],
          onChanged: busy
              ? null
              : (value) {
                  if (value == null) return;
                  run(() async {
                    await chat.selectModel(value);
                    if (chat.model != value) {
                      throw StateError(
                        chat.error ?? 'Could not select this model.',
                      );
                    }
                  });
                },
        )
      else
        const Text('Configure a Dolores model to continue.'),
      const SizedBox(height: 12),
      Wrap(
        spacing: 8,
        children: [
          TextButton(
            onPressed: busy ? null : () => setState(() => preview = null),
            child: const Text('Back to history'),
          ),
          FilledButton(
            onPressed: busy || draft.isEmpty || chat.model.isEmpty
                ? null
                : () => run(continueChat),
            child: const Text('Create continuation'),
          ),
        ],
      ),
    ];
  }
}
