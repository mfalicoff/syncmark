import 'dart:io' show Platform;

import 'package:flutter_secure_storage/flutter_secure_storage.dart';

import 'src/rust/api/syncmark.dart';

/// The BookOrbit KOReader sync login. Only the key (MD5 of the password) is stored.
class Account {
  const Account({required this.serverUrl, required this.username, required this.key});

  final String serverUrl;
  final String username;
  final String key;

  Connection connection() => Connection(
    serverUrl: serverUrl,
    username: username,
    key: key,
    deviceModel: Platform.isIOS
        ? 'iPhone'
        : Platform.isAndroid
        ? 'Android'
        : Platform.operatingSystem,
  );
}

abstract class AccountStore {
  Future<Account?> load();
  Future<void> save(Account account);
  Future<void> clear();
}

/// Keeps the login in the iOS Keychain / Android Keystore.
class SecureAccountStore implements AccountStore {
  static const _storage = FlutterSecureStorage();
  static const _server = 'server_url';
  static const _user = 'username';
  static const _key = 'key';

  @override
  Future<Account?> load() async {
    final server = await _storage.read(key: _server);
    final user = await _storage.read(key: _user);
    final key = await _storage.read(key: _key);
    if (server == null || user == null || key == null) return null;
    return Account(serverUrl: server, username: user, key: key);
  }

  @override
  Future<void> save(Account account) async {
    await _storage.write(key: _server, value: account.serverUrl);
    await _storage.write(key: _user, value: account.username);
    await _storage.write(key: _key, value: account.key);
  }

  @override
  Future<void> clear() => _storage.deleteAll();
}

class MemoryAccountStore implements AccountStore {
  MemoryAccountStore([this.account]);

  Account? account;

  @override
  Future<Account?> load() async => account;

  @override
  Future<void> save(Account account) async => this.account = account;

  @override
  Future<void> clear() async => account = null;
}
