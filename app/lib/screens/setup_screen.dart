import 'package:material_ui/material_ui.dart';

import '../account.dart';
import '../src/rust/api/syncmark.dart';
import '../theme.dart';
import '../widgets/field_tile.dart';

/// Connect to BookOrbit with the KOReader sync login (BookOrbit: Settings > KOReader).
class SetupScreen extends StatefulWidget {
  const SetupScreen({super.key, required this.app, required this.store, required this.onConnected});

  final SyncMarkApp app;
  final AccountStore store;
  final ValueChanged<Account> onConnected;

  @override
  State<SetupScreen> createState() => _SetupScreenState();
}

class _SetupScreenState extends State<SetupScreen> {
  final _server = TextEditingController();
  final _user = TextEditingController();
  final _password = TextEditingController();
  bool _busy = false;
  bool _showPassword = false;
  static final _fieldText = geist(17, weight: FontWeight.w500);
  String? _error;

  @override
  void dispose() {
    _server.dispose();
    _user.dispose();
    _password.dispose();
    super.dispose();
  }

  Future<void> _connect() async {
    var server = _server.text.trim();
    if (server.isNotEmpty && !server.contains('://')) server = 'https://$server';
    final account = Account(
      serverUrl: server,
      username: _user.text.trim(),
      key: credentialKey(password: _password.text),
    );
    setState(() {
      _busy = true;
      _error = null;
    });
    try {
      await checkConnection(connection: account.connection(), deviceId: widget.app.deviceId());
      await widget.store.save(account);
      widget.onConnected(account);
    } catch (e) {
      setState(() => _error = e.toString());
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    return Scaffold(
      body: SafeArea(
        child: LayoutBuilder(
          builder: (context, constraints) => SingleChildScrollView(
            padding: const EdgeInsets.fromLTRB(20, 32, 20, 20),
            child: ConstrainedBox(
              constraints: BoxConstraints(minHeight: constraints.maxHeight - 52),
              child: IntrinsicHeight(
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.stretch,
                  children: [
                    Padding(
                      padding: const EdgeInsets.symmetric(horizontal: 4),
                      child: Column(
                        crossAxisAlignment: CrossAxisAlignment.start,
                        children: [
                          Container(
                            width: 56,
                            height: 56,
                            decoration: BoxDecoration(color: Palette.lime, borderRadius: BorderRadius.circular(18)),
                            child: const Icon(Icons.bookmark_rounded, color: Palette.background, size: 28),
                          ),
                          const SizedBox(height: 18),
                          Text('Connect your\nBookOrbit', style: theme.textTheme.headlineLarge),
                          const SizedBox(height: 14),
                          Text(
                            'Pages you reach on paper, and the time you spend reading, go to your own server.',
                            style: geist(15, color: Palette.muted, height: 1.5),
                          ),
                        ],
                      ),
                    ),
                    const SizedBox(height: 32),
                    FieldTile(
                      label: 'Server address',
                      child: TextField(
                        key: const Key('server'),
                        controller: _server,
                        style: _fieldText,
                        decoration: FieldTile.bare(hint: 'books.example.com'),
                        keyboardType: TextInputType.url,
                        autocorrect: false,
                        textInputAction: TextInputAction.next,
                      ),
                    ),
                    const SizedBox(height: 8),
                    FieldTile(
                      label: 'KOReader username',
                      child: TextField(
                        key: const Key('username'),
                        controller: _user,
                        style: _fieldText,
                        decoration: FieldTile.bare(),
                        autocorrect: false,
                        autofillHints: const [AutofillHints.username],
                        textInputAction: TextInputAction.next,
                      ),
                    ),
                    const SizedBox(height: 8),
                    FieldTile(
                      label: 'KOReader password',
                      trailing: IconButton(
                        tooltip: _showPassword ? 'Hide password' : 'Show password',
                        style: IconButton.styleFrom(backgroundColor: Palette.surfaceHighest),
                        onPressed: () => setState(() => _showPassword = !_showPassword),
                        icon: Icon(_showPassword ? Icons.visibility_off_rounded : Icons.visibility_rounded, size: 20),
                      ),
                      child: TextField(
                        key: const Key('password'),
                        controller: _password,
                        style: _fieldText,
                        decoration: FieldTile.bare(),
                        obscureText: !_showPassword,
                        autofillHints: const [AutofillHints.password],
                        onSubmitted: (_) => _connect(),
                      ),
                    ),
                    const SizedBox(height: 16),
                    Padding(
                      padding: const EdgeInsets.symmetric(horizontal: 4),
                      child: Text.rich(
                        TextSpan(
                          style: geist(13, color: Palette.muted, height: 1.5),
                          children: [
                            const TextSpan(text: "Use the sync user from BookOrbit's "),
                            TextSpan(
                              text: 'Settings › KOReader',
                              style: geist(13, weight: FontWeight.w500, color: Palette.text),
                            ),
                            const TextSpan(text: ", not your web login. Away from home you'll need an https address."),
                          ],
                        ),
                      ),
                    ),
                    if (_error != null) ...[
                      const SizedBox(height: 16),
                      Container(
                        key: const Key('connect-error'),
                        padding: const EdgeInsets.all(16),
                        decoration: BoxDecoration(
                          color: theme.colorScheme.errorContainer,
                          borderRadius: BorderRadius.circular(20),
                        ),
                        child: Row(
                          crossAxisAlignment: CrossAxisAlignment.start,
                          children: [
                            Icon(Icons.error_outline_rounded, color: theme.colorScheme.onErrorContainer, size: 20),
                            const SizedBox(width: 10),
                            Expanded(
                              child: Text(
                                _error!,
                                style: geist(13, color: theme.colorScheme.onErrorContainer, height: 1.45),
                              ),
                            ),
                          ],
                        ),
                      ),
                    ],
                    const Spacer(),
                    const SizedBox(height: 24),
                    FilledButton(
                      key: const Key('connect'),
                      onPressed: _busy ? null : _connect,
                      child: Text(_busy ? 'Connecting…' : 'Connect'),
                    ),
                    const SizedBox(height: 14),
                    Text(
                      'Only a hash of the password is kept, in the Keychain.',
                      textAlign: TextAlign.center,
                      style: geist(12, color: Palette.faint),
                    ),
                  ],
                ),
              ),
            ),
          ),
        ),
      ),
    );
  }
}
