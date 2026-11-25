import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:flutter/foundation.dart';
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import 'bridge.dart';
import 'theme.dart';

const _channel = MethodChannel('dolores/web-panel');

Future<void> showBoundWebPanel(
  BuildContext context, {
  required ChatBridge bridge,
  required String session,
  required String title,
  required Map<String, Object?> request,
  String? original,
  bool Function()? isCurrent,
  Future<void> Function()? onSubmit,
  Widget? runControls,
}) async {
  Future<dynamic> native(Map<String, Object?> fields) => bridge.call({
    'command': 'webPanel',
    'session': session,
    'request': fields,
  });

  final panel = await native(request) as Map;
  final token = panel['token'] as String;
  try {
    if (!context.mounted || isCurrent?.call() == false) return;
    await showWebPanel(
      context,
      title: title,
      content: (panel['content'] as Map).cast<String, Object?>(),
      original: original,
      runControls: runControls,
      onRequest: (message) async {
        if (isCurrent?.call() == false) {
          throw StateError('This panel belongs to another chat.');
        }
        final operation = message.remove('operation');
        final result = await native({
          ...message,
          'action': operation,
          'token': token,
        });
        if (operation == 'submit' && isCurrent?.call() != false) {
          await onSubmit?.call();
        }
        return result;
      },
    );
  } finally {
    await native({'action': 'close', 'token': token});
  }
}

Future<void> showWebPanel(
  BuildContext context, {
  required String title,
  required Map<String, Object?> content,
  String? original,
  Future<Object?> Function(Map<String, Object?> message)? onRequest,
  Widget? runControls,
}) => showDialog<void>(
  context: context,
  barrierDismissible: false,
  animationStyle: AnimationStyle.noAnimation,
  builder: (_) => _WebPanel(
    title: title,
    content: content,
    original: original,
    onRequest: onRequest,
    runControls: runControls,
  ),
);

class _WebPanel extends StatefulWidget {
  final String title;
  final Map<String, Object?> content;
  final String? original;
  final Future<Object?> Function(Map<String, Object?> message)? onRequest;
  final Widget? runControls;

  const _WebPanel({
    required this.title,
    required this.content,
    this.original,
    this.onRequest,
    this.runControls,
  });

  @override
  State<_WebPanel> createState() => _WebPanelState();
}

class _WebPanelState extends State<_WebPanel> with WidgetsBindingObserver {
  static int _sequence = 0;
  final _anchor = GlobalKey();
  final _closeButton = FocusNode();
  final _footerButton = FocusNode();
  final _browserFocus = FocusNode();
  final Set<int> _pending = {};
  String _token = '';
  bool _opened = false, _ready = false, _rendered = false, _source = false;
  String? _error, _appearance;
  Map<String, Object?>? _action;
  List<int>? _bounds;
  Timer? _deadline;
  bool _confirming = false;
  int _stateSequence = 0;

  @override
  void initState() {
    super.initState();
    WidgetsBinding.instance.addObserver(this);
    _open();
  }

  Future<void> _call(String method, [Map<String, Object?> fields = const {}]) =>
      _channel.invokeMethod<void>(method, {'token': _token, ...fields});

  Future<void> _post(Map<String, Object?> message) => _call('post', {
    'json': jsonEncode({'v': 1, ...message}),
  });

  Future<void> _open() async {
    if (!Platform.isWindows) {
      _error = 'Plugin panels are available on Windows.';
      return;
    }
    _token = '${DateTime.now().microsecondsSinceEpoch}-${++_sequence}';
    _opened = true;
    _channel.setMethodCallHandler(_incoming);
    _deadline = Timer(
      const Duration(seconds: 15),
      () => _fail('The local plugin panel did not start.'),
    );
    try {
      await _call('open');
    } catch (error) {
      _fail(_message(error));
    }
  }

  Future<void> _incoming(MethodCall event) async {
    if (!mounted || !_opened) return;
    final envelope = event.arguments;
    if (envelope is! Map || envelope['token'] != _token) return;
    final data = envelope['data'];
    if (data is! String) return;
    if (event.method == 'focusOut') {
      if (data == 'next' &&
          _footerButton.context != null &&
          _footerButton.canRequestFocus) {
        _footerButton.requestFocus();
      } else {
        _closeButton.requestFocus();
      }
      return;
    }
    if (event.method == 'failure') {
      _fail(data);
      return;
    }
    if (event.method != 'message') return;

    try {
      final value = jsonDecode(data);
      if (value is! Map<String, Object?> || value['v'] != 1) return;
      switch (value['type']) {
        case 'ready' when !_ready:
          _ready = true;
          await _post({...widget.content, ..._style(), 'type': 'open'});
        case 'rendered' when _ready && !_rendered:
          _deadline?.cancel();
          setState(() => _rendered = true);
        case 'close' when _rendered && !_source:
          Navigator.pop(context);
        case 'failure':
          _fail(
            value['detail'] as String? ?? 'The plugin panel could not render.',
          );
        case 'action' when _rendered && !_source && widget.onRequest != null:
          final name = value['name'];
          final interaction = value['interaction'];
          if (_action == null && name is String && interaction is String) {
            if (name.isNotEmpty && name.length <= 120) {
              final payload = value['payload'];
              if (payload is! Map ||
                  utf8.encode(jsonEncode(payload)).length > 4096) {
                throw StateError(
                  'This GenUI action contains invalid or oversized data.',
                );
              }
              setState(() {
                _action = {
                  'name': name,
                  'interaction': interaction,
                  'payload': payload,
                };
                _error = null;
              });
            }
          }
        case 'state' when _rendered:
          await widget.onRequest?.call({
            'operation': 'state',
            'sequence': ++_stateSequence,
            'state': value['state'],
          });
        case 'request' when _ready:
          await _request(value);
      }
    } catch (error) {
      if (mounted) setState(() => _error = _message(error));
    }
  }

  Future<void> _request(Map<String, Object?> value) async {
    final id = value['id'];
    if (id is! int || id < 1 || _pending.length >= 16 || !_pending.add(id)) {
      return;
    }
    try {
      final handler = widget.onRequest;
      if (handler == null || value['operation'] != 'rpc') {
        throw StateError('This plugin operation is unavailable.');
      }
      final result = await handler({
        'operation': 'rpc',
        'payload': value['payload'],
      });
      if (_opened) await _post({'type': 'result', 'id': id, 'result': result});
    } catch (error) {
      if (_opened) {
        await _post({'type': 'result', 'id': id, 'error': _message(error)});
      }
    } finally {
      _pending.remove(id);
    }
  }

  Future<void> _confirm() async {
    final action = _action;
    if (action == null || _confirming) return;
    setState(() => _confirming = true);
    try {
      await widget.onRequest!({'operation': 'submit', ...action});
      if (mounted) setState(() => _action = null);
    } catch (error) {
      if (mounted) setState(() => _error = _message(error));
    } finally {
      if (mounted) setState(() => _confirming = false);
    }
  }

  Map<String, Object?> _style() => {
    'theme': Theme.of(context).brightness.name,
    'language': Localizations.localeOf(context).toLanguageTag(),
    'reducedMotion':
        MediaQuery.disableAnimationsOf(context) ||
        MediaQuery.accessibleNavigationOf(context),
  };

  static String _message(Object exception) => switch (exception) {
    PlatformException(:final message) => message ?? 'Plugin panel unavailable.',
    _ => exception.toString(),
  };

  void _fail(String message) {
    if (!mounted) return;
    _close();
    setState(() {
      _error = message;
      _rendered = false;
      _ready = false;
      _action = null;
    });
  }

  void _close() {
    _deadline?.cancel();
    if (!_opened) return;
    _opened = false;
    _channel.setMethodCallHandler(null);
    unawaited(_call('close').onError((_, _) {}));
  }

  void _layout() {
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (!mounted || !_opened || !_rendered || _source) return;
      final box = _anchor.currentContext?.findRenderObject() as RenderBox?;
      if (box == null || !box.hasSize) return;
      final start = box.localToGlobal(Offset.zero);
      final end = start + Offset(box.size.width, box.size.height);
      final scale = View.of(context).devicePixelRatio;
      final bounds = [
        (start.dx * scale).round(),
        (start.dy * scale).round(),
        (end.dx * scale).round(),
        (end.dy * scale).round(),
      ];
      if (!listEquals(bounds, _bounds)) {
        _bounds = bounds;
        unawaited(
          _call('bounds', {'bounds': bounds})
              .then((_) async {
                if (_opened && !_source) await _call('show');
              })
              .catchError((Object error) => _fail(_message(error))),
        );
      }
      final style = _style();
      final signature = jsonEncode(style);
      if (_appearance != signature) {
        _appearance = signature;
        unawaited(
          _post({'type': 'appearance', ...style})
              .catchError((Object error) => _fail(_message(error))),
        );
      }
    });
  }

  @override
  void didChangeMetrics() => _layout();

  @override
  void dispose() {
    _close();
    WidgetsBinding.instance.removeObserver(this);
    _browserFocus.dispose();
    _footerButton.dispose();
    _closeButton.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    _layout();
    final palette = Palette(Theme.of(context).brightness == Brightness.dark);
    final color = Theme.of(context).colorScheme.error;
    final size = MediaQuery.sizeOf(context);
    final original = widget.original;
    final action = _action;
    return Dialog(
      insetPadding: const EdgeInsets.all(16),
      backgroundColor: palette.surface,
      child: SizedBox(
        width: UiTokens.contentWidth,
        height: size.height * 0.82,
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            Padding(
              padding: const EdgeInsets.fromLTRB(16, 10, 8, 6),
              child: Row(
                children: [
                  Expanded(
                    child: Text(
                      widget.title,
                      style: Theme.of(context).textTheme.titleMedium,
                    ),
                  ),
                  if (widget.runControls != null) widget.runControls!,
                  IconButton(
                    focusNode: _closeButton,
                    tooltip: 'Close panel',
                    onPressed: () => Navigator.pop(context),
                    icon: const Icon(Icons.close),
                  ),
                ],
              ),
            ),
            if (_error case final String error)
              Padding(
                padding: const EdgeInsets.symmetric(
                  horizontal: 16,
                  vertical: 6,
                ),
                child: Text(error, style: TextStyle(color: color)),
              ),
            Expanded(
              child: original != null && (_source || !_opened)
                  ? SingleChildScrollView(
                      padding: const EdgeInsets.all(16),
                      child: SelectableText(original),
                    )
                  : !_rendered
                  ? _opened
                        ? const Center(child: CircularProgressIndicator())
                        : const SizedBox.shrink()
                  : Focus(
                      focusNode: _browserFocus,
                      onFocusChange: (active) {
                        if (active && _opened) unawaited(_call('focus'));
                      },
                      child: ColoredBox(key: _anchor, color: palette.bg),
                    ),
            ),
            if (action != null)
              Padding(
                padding: const EdgeInsets.fromLTRB(16, 8, 16, 0),
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Text('Send ${action['name']} to this chat'),
                    ConstrainedBox(
                      constraints: const BoxConstraints(maxHeight: 80),
                      child: SingleChildScrollView(
                        child: SelectableText(
                          const JsonEncoder.withIndent('  ')
                              .convert(action['payload']),
                        ),
                      ),
                    ),
                  ],
                ),
              ),
            Padding(
              padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 6),
              child: Wrap(
                alignment: WrapAlignment.end,
                spacing: 8,
                crossAxisAlignment: WrapCrossAlignment.center,
                children: [
                  if (action != null) ...[
                    TextButton(
                      focusNode: _footerButton,
                      onPressed: _confirming
                          ? null
                          : () => setState(() => _action = null),
                      child: const Text('Dismiss'),
                    ),
                    FilledButton(
                      onPressed: _confirming ? null : _confirm,
                      child: const Text('Send to chat'),
                    ),
                  ],
                  if (original != null && _rendered)
                    TextButton(
                      focusNode: action == null ? _footerButton : null,
                      onPressed: () {
                        if (!_source) unawaited(_call('hide'));
                        setState(() {
                          _source = !_source;
                          _bounds = null;
                        });
                      },
                      child: Text(_source ? 'Show panel' : 'Show source'),
                    ),
                ],
              ),
            ),
          ],
        ),
      ),
    );
  }
}
