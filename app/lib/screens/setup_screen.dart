import 'package:material_ui/material_ui.dart';

import '../account.dart';
import '../src/rust/api/syncmark.dart';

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
    return Scaffold(
      appBar: AppBar(title: const Text('Connect to BookOrbit')),
      body: ListView(
        padding: const EdgeInsets.all(16),
        children: [
          const Text('Use the KOReader sync login from BookOrbit: Settings > KOReader.'),
          const SizedBox(height: 16),
          TextField(
            controller: _server,
            decoration: const InputDecoration(labelText: 'Server', hintText: 'books.example.com'),
            keyboardType: TextInputType.url,
            autocorrect: false,
          ),
          TextField(
            controller: _user,
            decoration: const InputDecoration(labelText: 'KOReader username'),
            autocorrect: false,
          ),
          TextField(
            controller: _password,
            decoration: const InputDecoration(labelText: 'KOReader password'),
            obscureText: true,
            onSubmitted: (_) => _connect(),
          ),
          const SizedBox(height: 24),
          FilledButton(onPressed: _busy ? null : _connect, child: Text(_busy ? 'Connecting…' : 'Connect')),
          if (_error != null) ...[
            const SizedBox(height: 16),
            Text(_error!, style: TextStyle(color: Theme.of(context).colorScheme.error)),
          ],
        ],
      ),
    );
  }
}
