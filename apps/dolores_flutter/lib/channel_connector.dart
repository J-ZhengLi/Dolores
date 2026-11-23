import 'package:flutter/material.dart';

import 'app_dropdown.dart';
import 'bridge.dart';
import 'form_field_layout.dart';

class ChannelConnector extends StatefulWidget {
  const ChannelConnector({
    super.key,
    required this.bridge,
    required this.installation,
    required this.revision,
    required this.serviceRunning,
    required this.onChanged,
  });

  final ChatBridge bridge;
  final String installation;
  final int revision;
  final bool serviceRunning;
  final VoidCallback onChanged;

  @override
  State<ChannelConnector> createState() => _ChannelConnectorState();
}

class _ChannelConnectorState extends State<ChannelConnector> {
  Map? account;
  String? error;
  bool loading = true;
  bool hasCredential = false;

  Future<dynamic> call(
    String action, [
    Map<String, dynamic> fields = const {},
  ]) => widget.bridge.call({
    'command': 'channelSettings',
    'request': {'action': action, ...fields},
  });

  @override
  void initState() {
    super.initState();
    load();
  }

  Future<void> load() async {
    try {
      final result = await call('list') as Map;
      final selected =
          (result['items'] as List)
                  .where(
                    (item) =>
                        item['account']['installation'] == widget.installation,
                  )
                  .firstOrNull
              as Map?;
      if (mounted) {
        setState(() {
          account = selected?['account'] as Map?;
          hasCredential = selected?['hasCredential'] == true;
          error = null;
          loading = false;
        });
      }
    } catch (e) {
      if (mounted) {
        setState(() {
          error = e.toString();
          loading = false;
        });
      }
    }
  }

  Future<void> configure() async {
    final created = await showDialog<bool>(
      context: context,
      barrierDismissible: false,
      builder: (context) => _CreateConnector(
        save: (config) async {
          await call('create', {
            'installation': widget.installation,
            'revision': widget.revision,
            'config': config,
          });
        },
      ),
    );
    if (created == true && mounted) {
      await load();
      if (mounted) widget.onChanged();
    }
  }

  Future<void> setEnabled(bool enabled) async {
    await update('setEnabled', {'enabled': enabled});
  }

  Future<void> update(
    String action, [
    Map<String, dynamic> fields = const {},
  ]) async {
    setState(() {
      loading = true;
      error = null;
    });
    try {
      await call(action, {
        'account': account!['id'],
        'revision': account!['revision'],
        ...fields,
      });
      if (mounted) widget.onChanged();
      await load();
    } catch (e) {
      if (mounted) {
        setState(() {
          loading = false;
          error = e.toString();
        });
      }
    }
  }

  Future<void> unlink() async {
    final confirm = await showDialog<bool>(
      context: context,
      builder: (context) => AlertDialog(
        title: const Text('Unlink connector?'),
        content: const Text(
          'Dolores will stop the listener, remove the app secret, and revoke desktop memory sharing. Saved channel activity stays available.',
        ),
        actions: [
          TextButton(
            onPressed: () => Navigator.pop(context),
            child: const Text('Cancel'),
          ),
          FilledButton(
            onPressed: () => Navigator.pop(context, true),
            child: const Text('Unlink connector'),
          ),
        ],
      ),
    );
    if (confirm == true && mounted) await update('unlink');
  }

  Future<void> replaceSecret() async {
    final secret = await showDialog<String>(
      context: context,
      builder: (context) => const _ReplaceSecret(),
    );
    if (secret != null && mounted) {
      await update('replaceSecret', {'secret': secret});
    }
  }

  @override
  Widget build(BuildContext context) {
    final enabled = account?['enabled'] == true;
    return Padding(
      padding: const EdgeInsets.only(top: 12),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          if (error case final String message) ...[
            Text(
              message,
              style: TextStyle(color: Theme.of(context).colorScheme.error),
            ),
            TextButton(
              onPressed: loading ? null : load,
              child: const Text('Refresh connector'),
            ),
          ],
          if (account == null && error == null)
            OutlinedButton(
              onPressed: loading || widget.serviceRunning ? null : configure,
              child: const Text('Set up Feishu or Lark'),
            ),
          if (account != null)
            SwitchListTile(
              contentPadding: EdgeInsets.zero,
              title: const Text('Feishu or Lark connector'),
              subtitle: Text(
                !enabled
                    ? 'Disabled'
                    : widget.serviceRunning
                    ? 'Listener active or starting'
                    : 'Use Start services to listen',
              ),
              value: enabled,
              onChanged: loading || (!hasCredential && !enabled)
                  ? null
                  : setEnabled,
            ),
          if (account != null)
            Wrap(
              spacing: 8,
              children: [
                if (hasCredential || enabled)
                  TextButton(
                    onPressed: loading ? null : unlink,
                    child: const Text('Unlink connector'),
                  ),
                if (!enabled)
                  TextButton(
                    onPressed: loading ? null : replaceSecret,
                    child: const Text('Replace app secret'),
                  ),
              ],
            ),
        ],
      ),
    );
  }
}

class _ReplaceSecret extends StatefulWidget {
  const _ReplaceSecret();

  @override
  State<_ReplaceSecret> createState() => _ReplaceSecretState();
}

class _ReplaceSecretState extends State<_ReplaceSecret> {
  final secret = TextEditingController();

  @override
  void dispose() {
    secret.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => AlertDialog(
    title: const Text('Replace app secret'),
    content: FieldLabel(
      label: 'App secret',
      child: TextField(
        controller: secret,
        obscureText: true,
        autocorrect: false,
        enableSuggestions: false,
        onChanged: (_) => setState(() {}),
      ),
    ),
    actions: [
      TextButton(
        onPressed: () => Navigator.pop(context),
        child: const Text('Cancel'),
      ),
      FilledButton(
        onPressed: secret.text.trim().isEmpty
            ? null
            : () => Navigator.pop(context, secret.text),
        child: const Text('Save secret'),
      ),
    ],
  );
}

class _CreateConnector extends StatefulWidget {
  const _CreateConnector({required this.save});
  final Future<void> Function(Map<String, dynamic>) save;

  @override
  State<_CreateConnector> createState() => _CreateConnectorState();
}

class _CreateConnectorState extends State<_CreateConnector> {
  final appId = TextEditingController();
  final botOpenId = TextEditingController();
  final ownerOpenId = TextEditingController();
  final secret = TextEditingController();
  final form = GlobalKey<FormState>();
  String domain = 'feishu';
  bool busy = false;
  bool groups = false;
  String? error;

  @override
  void dispose() {
    for (final controller in [appId, botOpenId, ownerOpenId, secret]) {
      controller.dispose();
    }
    super.dispose();
  }

  Future<void> save() async {
    if (!form.currentState!.validate()) return;
    setState(() {
      busy = true;
      error = null;
    });
    try {
      await widget.save({
        'domain': domain,
        'appId': appId.text.trim(),
        'botOpenId': botOpenId.text.trim(),
        'ownerOpenId': ownerOpenId.text.trim(),
        'secret': secret.text,
        'allowGroups': groups,
      });
      if (mounted) Navigator.pop(context, true);
    } catch (e) {
      if (mounted) {
        setState(() {
          error = e.toString();
          busy = false;
        });
      }
    }
  }

  Widget field(
    String name,
    TextEditingController controller, {
    bool hidden = false,
  }) => FieldLabel(
    label: name,
    child: TextFormField(
      controller: controller,
      enabled: !busy,
      obscureText: hidden,
      autocorrect: false,
      enableSuggestions: false,
      validator: (text) => (text ?? '').trim().isEmpty ? 'Enter $name' : null,
    ),
  );

  @override
  Widget build(BuildContext context) => PopScope(
    canPop: !busy,
    child: AlertDialog(
      title: const Text('Set up Feishu or Lark'),
      content: SizedBox(
        width: 420,
        child: SingleChildScrollView(
          child: Form(
            key: form,
            child: Column(
              mainAxisSize: MainAxisSize.min,
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: [
                FieldLabel(
                  label: 'Platform',
                  child: AppDropdown<String>(
                    initialValue: domain,
                    onChanged: busy
                        ? null
                        : (value) => setState(() => domain = value!),
                    items: const [
                      DropdownMenuItem(value: 'feishu', child: Text('Feishu')),
                      DropdownMenuItem(value: 'lark', child: Text('Lark')),
                    ],
                  ),
                ),
                const SizedBox(height: 12),
                field('App ID', appId),
                const SizedBox(height: 12),
                field('Bot Open ID', botOpenId),
                const SizedBox(height: 12),
                field('Owner Open ID', ownerOpenId),
                const SizedBox(height: 12),
                field('App secret', secret, hidden: true),
                SwitchListTile(
                  contentPadding: EdgeInsets.zero,
                  title: const Text('Accept group mentions'),
                  value: groups,
                  onChanged: busy
                      ? null
                      : (value) => setState(() => groups = value),
                ),
                const Text(
                  'Starting services allows the bot to send native Dolores replies in the authorized chats.',
                ),
                if (error case final String message)
                  Text(
                    message,
                    style: TextStyle(
                      color: Theme.of(context).colorScheme.error,
                    ),
                  ),
              ],
            ),
          ),
        ),
      ),
      actions: [
        TextButton(
          onPressed: busy ? null : () => Navigator.pop(context),
          child: const Text('Cancel'),
        ),
        FilledButton(
          onPressed: busy ? null : save,
          child: Text(busy ? 'Saving…' : 'Save connector'),
        ),
      ],
    ),
  );
}
