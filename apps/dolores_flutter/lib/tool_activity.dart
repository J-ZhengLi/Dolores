import 'dart:convert';

import 'package:flutter/material.dart';
import 'package:path/path.dart' as path;

import 'chat.dart';
import 'theme.dart';
import 'edit_diff.dart';
import 'subagents.dart';
import 'bridge.dart';
import 'browser_settings.dart';

String toolLabel(dynamic name) => switch (name) {
  'request_user_input' => 'Your answer',
  'schedule_task' => 'Scheduled task',
  'manage_scheduled_task' => 'Task change',
  String value when value.startsWith('mcp_tool_') => 'External tool',
  'list_folder' => 'Folder listing',
  'search_text' => 'Text search',
  'edit_text_file' => 'File edit',
  'create_text_file' => 'File creation',
  'run_command' => 'Command',
  'command_session' => 'Command session',
  'inspect_harness' => 'Harness inspection',
  'harness_repair' => 'Repair proposal',
  'test_harness_repair' => 'Native evaluation',
  'build_harness_repair' => 'Native build',
  'delegate_tasks' => 'Subagents',
  'web_search' => 'Web search',
  'read_web_page' => 'Web page',
  'browser' => 'Browser',
  'inspect_desktop_capture' => 'Desktop screenshot',
  'desktop_control' || 'computer' => 'Computer use',
  'request_desktop_access' => 'Window access',
  _ => 'File read',
};

IconData toolActivityIcon(dynamic name) => switch (name) {
  'run_command' => Icons.terminal_outlined,
  'edit_text_file' || 'create_text_file' => Icons.edit_outlined,
  'computer' ||
  'desktop_control' ||
  'inspect_desktop_capture' => Icons.desktop_windows_outlined,
  'browser' || 'web_search' || 'read_web_page' => Icons.language_outlined,
  'delegate_tasks' => Icons.account_tree_outlined,
  _ => Icons.description_outlined,
};

Map? scheduledTaskReceipt(dynamic record) {
  if (!['schedule_task', 'manage_scheduled_task'].contains(record['name']) ||
      record['status'] != 'completed') {
    return null;
  }
  try {
    final result = jsonDecode('${record['content']}');
    if (result is Map &&
        result['task'] is String &&
        (result['task'] as String).isNotEmpty &&
        result['schedule'] is String &&
        (result['schedule'] as String).isNotEmpty &&
        (result['deleted'] != true ||
            record['name'] == 'manage_scheduled_task')) {
      return result;
    }
  } catch (_) {
    // Malformed receipts keep their original evidence and status.
  }
  return null;
}

String scheduledTaskSummary(Map receipt) =>
    '${receipt['deleted'] == true
        ? 'Deleted · '
        : receipt['paused'] == true
        ? 'Paused · '
        : ''}'
    '${receipt['schedule']}${receipt['usedDefaultTime'] == true ? ' · Default time' : ''}';

String scheduledTaskTitle(dynamic record) {
  final receipt = scheduledTaskReceipt(record);
  if (receipt == null) {
    // Failed preparation has no validated target. Keep the actual reason in
    // the receipt instead of presenting this host placeholder as the cause.
    if (record['target'] == 'Invalid or unavailable path') {
      return toolLabel(record['name']);
    }
    return '${record['target']}';
  }
  if (receipt['deleted'] == true) return 'Task deleted';
  if (receipt['paused'] == true) return 'Task paused';
  return record['name'] == 'schedule_task' ? 'Task scheduled' : 'Task updated';
}

String toolResultText(dynamic record) {
  final scheduled = scheduledTaskReceipt(record);
  if (scheduled != null) {
    return [
      scheduledTaskSummary(scheduled),
      if (scheduled['nextRun'] is num &&
          scheduled['paused'] != true &&
          scheduled['deleted'] != true)
        'Next: ${DateTime.fromMillisecondsSinceEpoch((scheduled['nextRun'] as num).toInt() * 1000).toLocal().toString().substring(0, 16)}',
      if (scheduled['model'] != null) 'Model: ${scheduled['model']}',
      'Skill: ${scheduled['skill'] ?? 'None'}',
      if (scheduled['lifecycleHooks'] is num && scheduled['lifecycleHooks'] > 0)
        'Lifecycle hooks: ${scheduled['lifecycleHooks']} reviewed',
      'Project: ${scheduled['project'] ?? 'No project'}',
      'Results: ${scheduled['destination'] ?? 'Scheduled → Results'}',
      if (scheduled['availability'] != null) '${scheduled['availability']}',
      'Task ID: ${scheduled['task']}',
    ].join('\n');
  }
  final content = '${record['content']}';
  if (![
    'completed',
    'failed',
    'incomplete',
    'edited',
    'created',
  ].contains(record['status'])) {
    return content;
  }
  try {
    final result = jsonDecode(content) as Map;
    if (record['name'] == 'request_user_input') {
      return (result['answers'] as List)
          .map((a) => '${a['question']}\n${a['answer']}')
          .join('\n\n');
    }
    if (record['name'] == 'test_harness_repair') {
      final trial = result['evaluation'] as Map? ?? result;
      String counts(String key) {
        final run = trial[key] as Map?;
        final passed = run == null
            ? trial['${key}Passed']
            : (run['passed'] as List? ?? []).length;
        final failed = run == null
            ? trial['${key}Failed']
            : (run['failed'] as List? ?? []).length;
        if (passed == null && failed == null) {
          return key == 'regression' && trial['status'] == 'qualified'
              ? 'passed; detailed counts retained locally'
              : 'not run';
        }
        return '${passed ?? 'unknown'} passed, ${failed ?? 'unknown'} failed';
      }

      return '${trial['status']} · Native evaluation\n'
          'Baseline: ${counts('baseline')}\nCandidate: ${counts('candidate')}\nRegressions: ${counts('regression')}\n'
          '${trial['note'] ?? result['note']}';
    }
    if (record['name'] == 'build_harness_repair') {
      final build = result['build'] as Map;
      final next = build['status'] == 'ready'
          ? 'Review installation or Restore in Settings → Advanced → Native repairs.'
          : 'Inspect the retained build and logs in Settings → Advanced → Native repairs. After resolving the failure, request a fresh build review.';
      return '${toolStatus(record)}\n${build['note']}\nBuild: ${build['id']}\nCandidate: ${build['candidateSourceId']}\n$next';
    }
    if (record['name'] == 'harness_repair') {
      if (result['repairIds'] is List) {
        return 'Retained repairs: ${(result['repairIds'] as List).join(', ')}\n${result['note'] ?? ''}';
      }
      final files = (result['files'] as List? ?? []).whereType<Map>();
      final source = result['source'] as Map?;
      return '${result['status']} · Revision ${result['revision']}\n'
          'Repair: ${result['repairId']}\nSource: ${result['sourceMatch']}\n'
          '${files.map((f) => '${f['path']} · ${f['changed'] == true ? 'changed' : 'baseline'}${f['protectedReview'] == true ? ' · protected review' : ''}').join('\n')}\n'
          '${result['artifactIntegrity'] == null ? '' : 'Saved files: ${result['artifactIntegrity']}\n'}'
          '${source == null ? '' : '\n${source['text']}\nCandidate: ${source['candidateId']}\n${source['hasMore'] == true ? 'Continue at line ${source['nextLine']}' : ''}\n'}'
          '${result['diffNotice'] ?? ''}\n${result['note'] ?? ''}';
    }
    if (record['name'] == 'web_search') {
      final sources = (result['results'] as List).whereType<Map>();
      return '${result['provider']} · ${sources.length} sources\nQuery: ${result['query']}\n\n${sources.map((s) => '${s['title']}\n${s['url']}\n${s['snippet']}').join('\n\n')}\n\n${result['note']}';
    }
    if (record['name'] == 'read_web_page') {
      return '${result['title']}\n${result['url']}\n${result['truncated'] == true ? 'Partial excerpt · Continue from character ${result['nextCharacter']}\n' : ''}\n${result['text']}\n\n${result['note']}';
    }
    if (record['name'] == 'browser') {
      return '${result['outcome']} · ${result['title'] ?? ''}\n${result['url'] ?? ''}\n${result['partial'] == true ? 'Partial page state\n' : ''}${result['recovery'] ?? ''}\n${result['text'] ?? ''}\n\n${result['controls'] ?? ''}\n${result['note'] ?? ''}';
    }
    if (record['name'] == 'computer') {
      if (result['windows'] is List) {
        return '${(result['windows'] as List).length} visible windows · No screenshot yet';
      }
      if (result['capture'] is Map) {
        final capture = result['capture'] as Map;
        final observation = capture['observation'] as Map;
        return 'Fresh screenshot · ${observation['target']['title']}\n${observation['width']} × ${observation['height']} image pixels\nCapture: ${capture['id']}';
      }
      return 'Input dispatched · Observe the window to verify the result.\n${result['action']}';
    }
    if (record['name'] == 'inspect_desktop_capture') {
      final capture = result['capture'] as Map;
      final observation = capture['observation'] as Map;
      return 'Shared screenshot · ${observation['target']['title']}\n${observation['width']} × ${observation['height']} image pixels · ${observation['dpi']} DPI\nCapture: ${capture['id']}\n${result['freshness']}\nUntrusted observation; no desktop input authority.';
    }
    if (record['name'] == 'delegate_tasks') {
      if (result['context'] is String ||
          result['interruptionRequested'] == true) {
        return const JsonEncoder.withIndent('  ').convert(result);
      }
      final usage = result['sharedUsage'] as Map?;
      if (usage == null) {
        return '${result['note'] ?? 'Child follow-up returned; verify actual evidence.'}';
      }
      return 'Shared task used ${usage['modelCalls'] ?? '?'} model calls and ${usage['toolCalls'] ?? '?'} tool operations when children returned.\n${result['note'] ?? ''}';
    }
    if ('${record['name']}'.startsWith('mcp_tool_')) {
      return '${result['execution'] == null ? '' : '${result['execution']}\n'}${result['isError'] == true ? 'Tool reported an error\n\n' : ''}${result['text'] ?? ''}';
    }
    if (record['name'] == 'run_command') {
      final outcome = switch (result['reason']) {
        'timedOut' => 'Stopped at the time limit',
        'outputLimit' => 'Stopped at the output limit',
        'processError' => 'Process status unavailable',
        _ => 'Exited ${result['exitCode'] ?? 'with unavailable status'}',
      };
      return '$outcome${result['truncated'] == true ? ' · Output shortened' : ''}'
          '${result['lossyUtf8'] == true ? '\nSome bytes could not be displayed as UTF-8.' : ''}'
          '${result['outputError'] == true ? '\nSome output could not be read.' : ''}'
          '${result['previewTruncated'] == true ? '\nPreview shortened; capture status is shown above.' : ''}'
          '${result['localLog'] is String ? '\nSaved command log: ${result['localLog']}\nOpen it locally or inspect selected lines using its literal path.' : ''}'
          '${result['outputLogs'] is Map && (result['outputLogs'] as Map).values.any((v) => v is String) ? '\nComplete output files: ${(result['outputLogs'] as Map).entries.where((e) => e.value is String).map((e) => '${e.key}: ${e.value}').join(', ')}' : ''}'
          '${result['logError'] == true ? '\nSome output could not be saved. Inspect files and the exit status before considering a new command.' : ''}'
          '\n\nStandard output:\n${result['stdout'] ?? ''}\n\nStandard error:\n${result['stderr'] ?? ''}';
    }
    if (record['name'] == 'create_text_file' && result['applied'] == true) {
      return 'Created one file · ${result['bytesAfter']} bytes'
          '${result['journalStatus'] == 'pending' ? '\nLocal intent saved; its receipt needs a check in Changes.' : ''}';
    }
    if (record['name'] == 'edit_text_file' && result['applied'] == true) {
      return 'Applied one file change · ${result['bytesBefore']} → ${result['bytesAfter']} bytes'
          '${result['journalStatus'] == 'pending' ? '\nLocal intent saved; its receipt needs a check in Changes.' : ''}';
    }
    final partial = result['truncated'] == true ? ' · Partial results' : '';
    if (record['name'] == 'list_folder') {
      final entries = result['entries'] as List;
      return 'Listed ${entries.length} entries$partial\n'
          'Skipped ${result['skippedEntries']} entries\n\n'
          '${entries.map((entry) => '${entry['path']}${entry['kind'] == 'folder' ? '/' : ''}').join('\n')}';
    }
    if (record['name'] == 'search_text') {
      final matches = result['matches'] as List;
      return '${matches.length} matching lines · Searched ${result['scannedFiles']} files$partial\n'
          'Skipped ${result['skippedFiles']} files and ${result['skippedEntries']} entries. Only eligible text files are searched.\n\n'
          '${matches.map((match) => '${match['path']}:${match['line']}\n${match['text']}').join('\n\n')}';
    }
  } catch (_) {
    // Legacy/unknown tool payloads remain literal and selectable.
  }
  return content;
}

String toolQueryText(dynamic record) {
  if (record['name'] == 'read_web_page') {
    final offset = int.tryParse('${record['query']}');
    if (offset == 0) return 'Read from page start';
    if (offset != null && offset > 0) return 'Read from character $offset';
    return 'Page request: ${record['query']}';
  }
  final label = switch (record['name']) {
    'browser' || 'computer' || 'desktop_control' => 'Operation',
    'delegate_tasks' => 'Plan',
    'inspect_harness' => 'Inspection',
    'harness_repair' => 'Repair',
    _ => 'Search',
  };
  return '$label: ${record['query']}';
}

bool missingCommandCheck(Iterable<dynamic> records, {bool summary = false}) {
  var unchecked = false;
  for (final r in records) {
    if ((r['name'] == 'create_text_file' && r['status'] == 'created') ||
        (r['name'] == 'edit_text_file' && r['status'] == 'edited')) {
      unchecked = true;
    } else if ((r['name'] == 'run_command' || r['name'] == 'command_session') &&
        (summary || r['command'] != null) &&
        !['denied', 'blocked', 'superseded', 'error'].contains(r['status'])) {
      unchecked = false;
    }
  }
  return unchecked;
}

class WorkResults extends StatelessWidget {
  const WorkResults({
    super.key,
    required this.work,
    required this.commandReview,
  });
  final Map work;
  final bool commandReview;

  @override
  Widget build(BuildContext context) {
    final items = work['items'] as List;
    final earlier = items.length - 3;
    Widget line(dynamic item) {
      final status = switch (item['status']) {
        'created' => 'Created',
        'edited' => 'Edited',
        'completed' => 'Exited 0',
        'failed' => 'Failed',
        'denied' => 'Denied',
        'blocked' => 'Blocked',
        'superseded' => 'Withdrawn',
        'error' => 'Error',
        _ => 'Incomplete',
      };
      final target = item['target'] == ''
          ? toolLabel(item['name'])
          : item['target'];
      return Text('$status · $target');
    }

    return Padding(
      padding: const EdgeInsets.only(top: 12),
      child: DefaultTextStyle.merge(
        style: TextStyle(
          color: Theme.of(context).colorScheme.onSurface,
          fontSize: 13,
        ),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            const Text(
              'Recorded work',
              style: TextStyle(fontWeight: FontWeight.w600),
            ),
            if (work['omitted'] == true)
              const Text(
                'Earlier actions omitted. See Run history for details.',
              ),
            if (earlier > 0)
              ExpansionTile(
                tilePadding: EdgeInsets.zero,
                dense: true,
                expandedCrossAxisAlignment: CrossAxisAlignment.start,
                expandedAlignment: Alignment.centerLeft,
                title: Text(
                  earlier == 1
                      ? '1 earlier action'
                      : '$earlier earlier actions',
                ),
                children: items.take(earlier).map(line).toList(),
              ),
            ...items.skip(earlier > 0 ? earlier : 0).map(line),
            if (work['unresolved'] == true && !commandReview)
              const Text('A failed or incomplete command still needs review.'),
            if (missingCommandCheck(items, summary: true))
              const Text(
                'No command check recorded after the last file change. Test results are unverified.',
              )
            else if (work['unresolved'] != true &&
                items.any((i) => i['status'] == 'completed'))
              const Text(
                'Review the command results to confirm what was tested.',
              ),
          ],
        ),
      ),
    );
  }
}

String toolStatus(dynamic record) {
  if (record['name'] == 'build_harness_repair' &&
      record['status'] == 'completed') {
    try {
      return jsonDecode('${record['content']}')['build']['status'] == 'ready'
          ? 'Build ready · installation needs review'
          : 'Build incomplete · proposal retained';
    } catch (_) {
      return 'Build incomplete · proposal retained';
    }
  }
  if (record['name'] == 'browser') {
    try {
      final outcome = jsonDecode('${record['content']}')['outcome'];
      if (outcome == 'stale') return 'Needs fresh review · no action ran';
      if (outcome == 'uncertain') return 'Action outcome uncertain';
    } catch (_) {
      /* Failure/legacy content stays literal. */
    }
  }
  if (record['name'] == 'test_harness_repair' &&
      record['status'] == 'completed') {
    try {
      final result = jsonDecode('${record['content']}') as Map;
      final trial = result['evaluation'] as Map? ?? result;
      return switch (trial['status']) {
        'qualified' => 'Tests qualified · installation needs review',
        'withheld' => 'Improvement withheld',
        'stopped' => 'Stopped · proposal retained',
        _ => 'Verification incomplete',
      };
    } catch (_) {
      return 'Verification incomplete';
    }
  }
  final supervised = record['name'] == 'command_session';
  if ((!supervised && record['name'] != 'run_command') ||
      ['denied', 'blocked', 'superseded', 'error'].contains(record['status'])) {
    return '${record['status']}';
  }
  try {
    final data = jsonDecode('${record['content']}') as Map;
    if (supervised && data['sessions'] is List) return 'Session list';
    final result = supervised ? data['session'] as Map : data;
    final reason = result[supervised ? 'state' : 'reason'];
    if (supervised && ['starting', 'running', 'stopping'].contains(reason)) {
      return 'Session $reason';
    }
    if (reason != 'completed' ||
        result['exitCode'] is! int ||
        (data.containsKey('cleanupComplete') &&
            data['cleanupComplete'] != true) ||
        (supervised && result['cleanupComplete'] != true) ||
        result['truncated'] is! bool) {
      return 'Verification incomplete';
    }
    if (result['exitCode'] != 0) return 'Failed · exit ${result['exitCode']}';
    if ((result['outputRetained'] != true &&
            (result['truncated'] != false || result['lossyUtf8'] == true)) ||
        result['outputError'] == true ||
        result['logError'] == true) {
      return 'Verification incomplete';
    }
    return 'Exited 0';
  } catch (_) {
    return 'Verification incomplete';
  }
}

String? browserCaptureId(dynamic record) {
  try {
    final id = jsonDecode('${record['content']}')['capture'];
    return id is String &&
            RegExp(
              r'^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$',
            ).hasMatch(id)
        ? id
        : null;
  } catch (_) {
    return null;
  }
}

Map? desktopCaptureReference(dynamic record) {
  try {
    final capture = jsonDecode('${record['content']}')['capture'];
    return capture is Map &&
            capture['session'] is String &&
            capture['id'] is String &&
            RegExp(
              r'^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$',
            ).hasMatch(capture['id'])
        ? capture
        : null;
  } catch (_) {
    return null;
  }
}

List<dynamic> subagentReports(dynamic record) {
  try {
    final value = jsonDecode('${record['content']}');
    return value is Map && value['children'] is List
        ? (value['children'] as List).whereType<Map>().take(2).toList()
        : [];
  } catch (_) {
    return [];
  }
}

class ToolApprovalCard extends StatelessWidget {
  final ChatController chat;
  const ToolApprovalCard({super.key, required this.chat});
  @override
  Widget build(BuildContext context) {
    final request = chat.toolApproval;
    if (request == null) return const SizedBox.shrink();
    final p = Palette(Theme.of(context).brightness == Brightness.dark);
    final name = request['name'];
    final editing = name == 'edit_text_file';
    final creating = name == 'create_text_file';
    final repairing = name == 'harness_repair';
    final evaluating = name == 'test_harness_repair';
    final building = name == 'build_harness_repair';
    Map? sessionOperation;
    if (name == 'command_session' && request['query'] is String) {
      try {
        final decoded = jsonDecode(request['query'] as String);
        if (decoded is Map) sessionOperation = decoded;
      } on FormatException {
        // Retain the literal request below when an old receipt is malformed.
      }
    }
    final commandSession = name == 'command_session';
    final running =
        name == 'run_command' ||
        commandSession && sessionOperation?['operation'] == 'start';
    final external = request['mcp'] is Map;
    final isolation =
        (request['command'] as Map?)?['isolation'] ??
        (request['mcp'] as Map?)?['isolation'];
    final credentialNames =
        (request['mcp'] as Map?)?['credentialNames'] as List? ?? [];
    final remoteEndpoint =
        (request['mcp'] as Map?)?['remoteEndpoint'] as String?;
    final title = switch (name) {
      String value when value.startsWith('mcp_tool_') =>
        'Allow this external tool?',
      'list_folder' => 'Allow a folder listing?',
      'search_text' => 'Allow a text search?',
      'edit_text_file' => 'Apply this file change?',
      'create_text_file' => 'Create this file?',
      'run_command' => 'Run this command?',
      'command_session' =>
        sessionOperation?['operation'] == 'input'
            ? 'Send this input to the command?'
            : 'Allow this command operation?',
      'inspect_harness' => 'Inspect the running harness?',
      'harness_repair' => 'Review this repair step?',
      'test_harness_repair' => 'Build and test this repair?',
      'build_harness_repair' => 'Build this qualified repair?',
      'delegate_tasks' =>
        '${request['target']}'.startsWith('Child ')
            ? 'Supervise this child?'
            : 'Delegate these scoped tasks?',
      'web_search' => 'Share this web search query?',
      'read_web_page' => 'Read this public web page?',
      'browser' => 'Allow this browser operation?',
      'desktop_control' || 'computer' => 'Allow this desktop input?',
      _ => 'Allow a file read?',
    };
    final disclosure = switch (name) {
      'command_session' =>
        'The exact operation below addresses one task-owned command. Input may cause further file or network effects. A written receipt means delivery to stdin, not completion of those effects. Output goes to ${chat.model} and local history. Stop closes owned processes; completed effects may remain.',
      'desktop_control' || 'computer' => 'Review the exact action and selected window below. Coordinates use the latest screenshot. This may submit data or change files through that application. Input receipts prove dispatch only; Dolores must observe again. Stop or failure can leave effects; inspect before repeating. Desktop access is separate from folder access.',
      'browser' =>
        'Uses one fresh visible browser for this run. Review the literal operation below. Click/input can submit data or cause external effects and always need fresh approval. Only this origin loads; no saved profile, passwords, uploads/downloads or popups. Page text/state goes to ${chat.model} and local evidence. Screenshots stay local. Stop closes owned resources; submitted effects may remain.',
      'web_search' =>
        'Send the exact query to the displayed search endpoint. A configured paid API may consume quota. Up to five source URLs/snippets are shared with ${chat.model} and retained in run evidence. Retrieved text cannot grant permissions. No automatic retries or provider switching.',
      'read_web_page' =>
        'Send this URL to its public HTTPS host without login, cookies or scripts. Download at most 256 KiB within 20 seconds; share an 8 KiB excerpt with ${chat.model} and keep it in run evidence. Redirects and private networks are refused. Retrieved text is untrusted.',
      'delegate_tasks' => 'Review the exact goals, scopes and optional models, or the named child operation below. Children share the parent’s task limits. Follow-ups retain scope, model, permissions and a cumulative four model/four file-operation cap. Each file operation follows current permissions. Stop reaches all children; applied changes remain. Reports require parent verification.',
      'inspect_harness' =>
        'Share the selected running capabilities or bounded bundled source with ${chat.model}? This is read-only and cannot update Dolores or grant permissions. Results are kept with a completed reply.',
      'harness_repair' =>
        'Review matching source and the proposed diff in Dolores’s separate repair storage. Your project stays unchanged. This step cannot compile, execute tests or install a replacement app. Results go to ${chat.model} and retained local evidence. Native execution and installation need separate review.',
      'test_harness_repair' =>
        'Build and run the same reviewed reproduction test against matching baseline and candidate, then run candidate library regressions in separate repair storage. Build scripts and native code run with your account permissions and can access files, network or processes; this is not an OS sandbox. At most three commands, each with 300 seconds and 256 KiB output. Candidate runs only after a complete baseline test failure. Tests stay fixed; Stop preserves the proposal and available evidence. Results go to ${chat.model}. This cannot install, restart or replay your task.',
      'build_harness_repair' =>
        'Build a Windows release DLL from the exact qualified trial and source below, using installed Cargo offline with locked dependencies. Native build scripts run with this account’s permissions; this is not an OS sandbox. One command, 300 seconds and 256 KiB output. Stop, failure or stale source retains the proposal and logs. This copies the complete normal bundle into private repair storage and changes only its DLL. Results go to ${chat.model}. Installation and Restore require separate user review in Native repairs; no restart or task replay occurs here.',
      String value when value.startsWith('mcp_tool_') =>
        remoteEndpoint != null
            ? 'Sends the exact arguments to the reviewed remote MCP endpoint, using its saved authentication. It may change external data. Effects may remain after Stop and are not recorded in Changes. Results are shared with ${chat.model} and saved with a completed reply. Limit: 30 seconds · 8 KiB text.'
            : 'Starts the reviewed server with your permissions. It can change files outside this folder and use the network. Effects may remain after Stop and are not recorded in Changes. Results are shared with ${chat.model} and saved with a completed reply. Limit: 30 seconds · 8 KiB text.${credentialNames.isEmpty ? '' : '\nServer receives saved credentials: ${credentialNames.join(', ')}.'}',
      'list_folder' =>
        'Share up to 100 file and folder names with ${chat.model}? This allows one listing. Results are kept with a completed reply.',
      'search_text' =>
        'Scan up to 64 text files and 256 KiB under this folder? Matching snippets are shared with ${chat.model} and kept with a completed reply. Reading a whole file needs another decision.',
      'edit_text_file' => 'Review the diff before applying this one change. Local before and after snapshots are saved in Changes, even if the reply stops or fails. A changed file needs a fresh preview.',
      'create_text_file' => 'Review the complete addition. Create one small text file in an existing folder; an occupied path is never replaced. A local snapshot is saved in Changes, even if the reply stops or fails. Removing it later needs another review.',
      'run_command' =>
        'Runs with your permissions. It can access or change files outside this folder and use the network. Command changes are not recorded in Changes and may remain after Stop. Output is shared with ${chat.model} and saved with a completed reply. Limit: ${request['command']?['timeout_seconds'] ?? 30} seconds · ${request['command']?['capture_bytes'] ?? 8192} bytes capture. Larger output is kept in a local log with a shortened preview.',
      _ =>
        'Share this file’s text with ${chat.model}? This allows one read. File contents are also kept with a completed reply.',
    };
    return Container(
      key: const Key('tool-approval'),
      width: double.infinity,
      margin: const EdgeInsets.only(bottom: 12),
      padding: const EdgeInsets.all(14),
      decoration: BoxDecoration(
        color: p.soft,
        border: Border.all(color: p.border),
        borderRadius: BorderRadius.circular(10),
      ),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        mainAxisSize: MainAxisSize.min,
        children: [
          ConstrainedBox(
            constraints: BoxConstraints(
              maxHeight:
                  editing ||
                      creating ||
                      repairing ||
                      evaluating ||
                      building ||
                      running ||
                      external
                  ? 270
                  : 180,
            ),
            child: SingleChildScrollView(
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Text(title, style: TextStyle(fontWeight: FontWeight.w600)),
                  if ('${request['callId']}'.startsWith('child.'))
                    Text(
                      'Requested by subagent ${'${request['callId']}'.split('.').elementAtOrNull(1) ?? ''}',
                      style: TextStyle(color: p.muted, fontSize: 11),
                    ),
                  const SizedBox(height: 6),
                  ConstrainedBox(
                    constraints: const BoxConstraints(maxHeight: 60),
                    child: SingleChildScrollView(
                      child: SelectableText(
                        request['target'] as String,
                        style: TextStyle(color: p.text),
                      ),
                    ),
                  ),
                  Text(
                    repairing || evaluating || building
                        ? 'Storage: Dolores repair workspace'
                        : name == 'computer' || name == 'desktop_control'
                        ? 'Target: observed application window'
                        : 'Folder: ${chat.workspaceKind == 'temporary' ? 'Temporary workspace' : path.basename(chat.workspaceRoot ?? '')}',
                    style: TextStyle(color: p.muted, fontSize: 12),
                  ),
                  if (running || external) ...[
                    const SizedBox(height: 6),
                    Text(
                      isolation is Map
                          ? 'Isolated command · network denied. The working folder is writable; additional listed folders are read-only. File changes may remain after Stop.'
                          : remoteEndpoint != null
                          ? 'Contacts the reviewed remote endpoint; external effects may remain after Stop.'
                          : external || running
                          ? 'Runs with your OS permissions; may change files or use the network. Effects may remain after Stop.'
                          : disclosure,
                      style: TextStyle(color: p.muted, fontSize: 12),
                    ),
                  ],
                  if (external) ...[
                    if (remoteEndpoint != null)
                      SelectableText(
                        'Endpoint: $remoteEndpoint',
                        key: const Key('mcp-approval-endpoint'),
                        style: const TextStyle(fontSize: 12),
                      ),
                    if (credentialNames.isNotEmpty)
                      Text(
                        'Server receives: ${credentialNames.join(', ')}',
                        style: TextStyle(color: p.muted, fontSize: 12),
                      ),
                    const SizedBox(height: 8),
                    SelectableText(
                      'Server: ${request['mcp']['server']}\nTool: ${request['mcp']['tool']}\nReviewed revision: ${request['mcp']['revision']}',
                      style: const TextStyle(fontSize: 12),
                    ),
                    const SizedBox(height: 6),
                    const Text(
                      'Exact arguments (JSON)',
                      style: TextStyle(fontSize: 11),
                    ),
                    SelectableText(
                      '${request['mcp']['arguments']}',
                      style: const TextStyle(
                        fontFamily: 'monospace',
                        fontSize: 12,
                      ),
                    ),
                  ],
                  if (isolation is Map) ...[
                    const SizedBox(height: 8),
                    SelectableText(
                      'Writable: ${isolation['workspace']}\nRead-only: ${((isolation['readonly_roots'] as List?) ?? []).join(', ')}\nThe runtime copy is read-only. Isolation setup failure stops this command.',
                      key: const Key('command-isolation-grants'),
                      style: const TextStyle(fontSize: 12),
                    ),
                  ],
                  if (running && request['command'] is Map) ...[
                    const SizedBox(height: 8),
                    const Text(
                      'Working folder',
                      style: TextStyle(fontSize: 11),
                    ),
                    SelectableText(
                      chat.workspaceRoot ?? '',
                      style: const TextStyle(
                        fontFamily: 'monospace',
                        fontSize: 12,
                      ),
                    ),
                    const SizedBox(height: 6),
                    const Text('Executable', style: TextStyle(fontSize: 11)),
                    SelectableText(
                      '${request['command']['executable']}',
                      style: const TextStyle(
                        fontFamily: 'monospace',
                        fontSize: 12,
                      ),
                    ),
                    if (((request['command']['inherit_env'] as List?) ?? [])
                        .isNotEmpty) ...[
                      const SizedBox(height: 6),
                      const Text(
                        'Environment variables to share with this command',
                        style: TextStyle(fontSize: 11),
                      ),
                      SelectableText(
                        (request['command']['inherit_env'] as List).join(', '),
                        style: const TextStyle(
                          fontFamily: 'monospace',
                          fontSize: 12,
                        ),
                      ),
                    ],
                    const SizedBox(height: 6),
                    const Text(
                      'Arguments (each line is one literal value)',
                      style: TextStyle(fontSize: 11),
                    ),
                    SelectableText(
                      ((request['command']['invocation']['args'] as List)
                              .isEmpty
                          ? 'No arguments'
                          : (request['command']['invocation']['args'] as List)
                                .asMap()
                                .entries
                                .map(
                                  (e) => '${e.key + 1}. ${jsonEncode(e.value)}',
                                )
                                .join('\n')),
                      style: const TextStyle(
                        fontFamily: 'monospace',
                        fontSize: 12,
                      ),
                    ),
                  ],
                  if (request['query'] is String) ...[
                    const SizedBox(height: 6),
                    Text(
                      name == 'delegate_tasks'
                          ? 'Exact child goals and file scopes:'
                          : name == 'inspect_harness'
                          ? 'Inspect this source/range:'
                          : repairing || evaluating || building
                          ? 'Exact repair step:'
                          : commandSession
                          ? 'Exact command operation and input (JSON):'
                          : name == 'computer' || name == 'desktop_control'
                          ? 'Exact window action (JSON):'
                          : name == 'read_text_file'
                          ? 'Read these lines (start:count):'
                          : name == 'web_search'
                          ? 'Exact query shared with the service:'
                          : name == 'read_web_page'
                          ? 'Start character in extracted text:'
                          : 'Find this exact text:',
                      style: TextStyle(fontSize: 12),
                    ),
                    SelectableText(
                      request['query'] as String,
                      style: const TextStyle(fontSize: 12),
                    ),
                    if (name == 'search_text')
                      const Text(
                        'Case-sensitive · Up to four folder levels',
                        style: TextStyle(fontSize: 11),
                      ),
                  ],
                  const SizedBox(height: 6),
                  if (!running && !external)
                    Text(switch (name) {
                      'command_session' => disclosure,
                      'desktop_control' || 'computer' => 'Input affects the selected window. Submission or deletion may be irreversible.',
                      'browser' => 'Click or input may submit data or change this website.',
                      'web_search' => 'The query and returned sources are shared with the search service and your model.',
                      'read_web_page' => 'The URL is sent to its host; extracted text is shared with your model.',
                      _ =>
                        editing || creating
                            ? 'Applies this change to the displayed file.'
                            : 'Shares this result with your model.',
                    }, style: TextStyle(color: p.muted, fontSize: 12)),
                  Material(
                    color: Colors.transparent,
                    child: ExpansionTile(
                      tilePadding: EdgeInsets.zero,
                      title: const Text('Operation details'),
                      children: [
                        SelectableText(
                          disclosure,
                          style: TextStyle(color: p.muted, fontSize: 12),
                        ),
                      ],
                    ),
                  ),
                  if ((editing ||
                          creating ||
                          repairing ||
                          evaluating ||
                          building) &&
                      request['diff'] is String) ...[
                    const SizedBox(height: 8),
                    EditDiff(
                      source: request['diff'] as String,
                      identity: 'approval-${request['callId']}',
                    ),
                  ],
                ],
              ),
            ),
          ),
          Wrap(
            spacing: 8,
            children: [
              TextButton(
                key: const Key('deny-tool'),
                onPressed: chat.stopping || chat.decidingTool
                    ? null
                    : () => chat.decideTool(false),
                child: const Text('Deny'),
              ),
              FilledButton(
                key: const Key('allow-tool'),
                onPressed: chat.stopping || chat.decidingTool
                    ? null
                    : () => chat.decideTool(true),
                child: Text(
                  chat.decidingTool
                      ? 'Sending decision…'
                      : running || external || evaluating || building
                      ? 'Run once'
                      : creating
                      ? 'Create once'
                      : editing
                      ? 'Apply once'
                      : 'Allow once',
                ),
              ),
            ],
          ),
        ],
      ),
    );
  }
}

class ToolRecords extends StatefulWidget {
  final ChatBridge? bridge;
  final List<dynamic> records;
  final int maxRecords;
  final bool compact;
  const ToolRecords({
    super.key,
    required this.records,
    this.maxRecords = 4,
    this.bridge,
    this.compact = false,
  }) : assert(maxRecords > 0);
  @override
  State<ToolRecords> createState() => _ToolRecordsState();
}

class _ToolRecordsState extends State<ToolRecords> {
  bool _showAll = false;

  @override
  Widget build(BuildContext context) {
    final p = Palette(Theme.of(context).brightness == Brightness.dark);
    final records = widget.records;
    final bridge = widget.bridge;
    final hiddenCount = (records.length - widget.maxRecords).clamp(
      0,
      records.length,
    );
    final visible = _showAll ? records : records.skip(hiddenCount);
    return Column(
      mainAxisSize: MainAxisSize.min,
      children: [
        for (final record in visible)
          Card(
            elevation: 0,
            color: widget.compact ? Colors.transparent : p.surface,
            margin: EdgeInsets.symmetric(vertical: widget.compact ? 4 : 3),
            shape: widget.compact
                ? RoundedRectangleBorder(
                    borderRadius: BorderRadius.circular(10),
                  )
                : null,
            child: ExpansionTile(
              key: PageStorageKey(
                'tool-record-${record['callId']}-${record['name']}-${record['target']}',
              ),
              dense: widget.compact,
              tilePadding: widget.compact
                  ? const EdgeInsets.symmetric(horizontal: 12)
                  : null,
              minTileHeight: widget.compact ? 40 : null,
              shape: widget.compact ? const Border() : null,
              collapsedShape: widget.compact ? const Border() : null,
              leading: Icon(
                widget.compact
                    ? toolActivityIcon(record['name'])
                    : Icons.description_outlined,
                size: widget.compact ? 16 : 18,
                color: p.muted,
              ),
              title: widget.compact
                  ? DefaultTextStyle(
                      style: Theme.of(context).textTheme.bodySmall!
                          .copyWith(color: p.muted),
                      child: Row(
                        children: [
                          Flexible(
                            child: Tooltip(
                              message: scheduledTaskTitle(record),
                              child: Text(
                                '${toolLabel(record['name'])} · ${scheduledTaskTitle(record)}',
                                maxLines: 1,
                                overflow: TextOverflow.ellipsis,
                              ),
                            ),
                          ),
                          const SizedBox(width: 4),
                          Flexible(
                            child: Text(
                              '· ${toolStatus(record)}',
                              maxLines: 1,
                              overflow: TextOverflow.ellipsis,
                            ),
                          ),
                        ],
                      ),
                    )
                  : Text(
                      scheduledTaskTitle(record),
                      maxLines: 2,
                      overflow: TextOverflow.ellipsis,
                      style: const TextStyle(fontSize: 12),
                    ),
              subtitle: widget.compact
                  ? null
                  : Text(switch (scheduledTaskReceipt(record)) {
                      final Map receipt => scheduledTaskSummary(receipt),
                      _ =>
                        '${toolLabel(record['name'])} · ${toolStatus(record)}',
                    }, style: TextStyle(fontSize: 11, color: p.muted)),
              childrenPadding: const EdgeInsets.all(12),
              expandedAlignment: Alignment.centerLeft,
              expandedCrossAxisAlignment: CrossAxisAlignment.stretch,
              children: [
                if ([
                      'inspect_desktop_capture',
                      'desktop_control',
                      'computer',
                    ].contains(record['name']) &&
                    bridge != null &&
                    desktopCaptureReference(record) != null)
                  BrowserCapturePreview(
                    bridge: bridge,
                    capture: desktopCaptureReference(record)!['id'],
                    desktopSession: desktopCaptureReference(record)!['session'],
                  ),
                if (record['name'] == 'browser' &&
                    bridge != null &&
                    browserCaptureId(record) != null)
                  BrowserCapturePreview(
                    bridge: bridge,
                    capture: browserCaptureId(record)!,
                  ),
                if (record['name'] == 'delegate_tasks' &&
                    subagentReports(record).isNotEmpty)
                  SubagentCards(children: subagentReports(record)),
                if (record['mcp'] is Map)
                  SelectableText(
                    key: PageStorageKey(
                      'tool-mcp-${record['callId']}-${record['name']}-${record['target']}',
                    ),
                    'Server: ${record['mcp']['server']}\nTool: ${record['mcp']['tool']}\nReviewed revision: ${record['mcp']['revision']}\nArguments: ${record['mcp']['arguments']}',
                    style: TextStyle(
                      color: p.muted,
                      fontFamily: 'monospace',
                      fontSize: 12,
                    ),
                  ),
                if (record['command'] is Map)
                  SelectableText(
                    key: PageStorageKey(
                      'tool-command-${record['callId']}-${record['name']}-${record['target']}',
                    ),
                    '${record['command']['program']}\n${(record['command']['args'] as List).asMap().entries.map((e) => '${e.key + 1}. ${jsonEncode(e.value)}').join('\n')}',
                    style: TextStyle(
                      color: p.muted,
                      fontFamily: 'monospace',
                      fontSize: 12,
                    ),
                  ),
                if (record['query'] is String &&
                    record['name'] != 'build_harness_repair')
                  SelectableText(
                    key: PageStorageKey(
                      'tool-query-${record['callId']}-${record['name']}-${record['target']}',
                    ),
                    toolQueryText(record),
                    style: TextStyle(color: p.muted, fontSize: 12),
                  ),
                ConstrainedBox(
                  constraints: const BoxConstraints(maxHeight: 180),
                  child: SingleChildScrollView(
                    key: PageStorageKey(
                      'tool-content-${record['callId']}-${record['name']}-${record['target']}',
                    ),
                    child: SelectableText(
                      toolResultText(record),
                      style: TextStyle(
                        fontFamily: 'monospace',
                        fontSize: 12,
                        color: p.text,
                      ),
                    ),
                  ),
                ),
                if (record['name'] == 'build_harness_repair' &&
                    record['query'] is String)
                  ExpansionTile(
                    key: PageStorageKey(
                      'tool-build-review-${record['callId']}-${record['name']}-${record['target']}',
                    ),
                    title: const Text('Build review details'),
                    children: [
                      SelectableText(
                        key: PageStorageKey(
                          'tool-build-review-text-${record['callId']}-${record['name']}-${record['target']}',
                        ),
                        record['query'] as String,
                        style: TextStyle(color: p.muted, fontSize: 12),
                      ),
                    ],
                  ),
                if (record['diff'] is String) ...[
                  const SizedBox(height: 8),
                  EditDiff(
                    source: record['diff'] as String,
                    identity: 'record-${record['callId']}',
                  ),
                ],
              ],
            ),
          ),
        if (hiddenCount > 0)
          Align(
            alignment: Alignment.centerLeft,
            child: TextButton(
              onPressed: () => setState(() => _showAll = !_showAll),
              child: Text(
                _showAll
                    ? 'Show recent actions'
                    : 'Show all ${records.length} actions',
              ),
            ),
          ),
      ],
    );
  }
}
