import 'dart:convert';
import 'dart:io';

import 'package:syncmark_app/account.dart';

/// A tiny BookOrbit kosync server on localhost, for widget tests that go through the real Rust
/// client: positions per document (with the device that saved them), page-stats uploads.
/// Start it inside `tester.runAsync`.
class FakeKosync {
  FakeKosync._(this._server) {
    _server.listen(_handle);
  }

  static Future<FakeKosync> start() async => FakeKosync._(await HttpServer.bind(InternetAddress.loopbackIPv4, 0));

  final HttpServer _server;

  /// document -> the stored kosync record.
  final positions = <String, Map<String, Object?>>{};

  /// Every PUT syncs/progress body.
  final pushes = <Map<String, Object?>>[];
  int pulls = 0;

  /// Answer everything with HTTP 503.
  bool down = false;

  Account get account => Account(serverUrl: 'http://127.0.0.1:${_server.port}', username: 'u', key: 'k');

  /// Another reader (KOReader on an e-reader) saved this position.
  void readElsewhere(String document, double percentage) => positions[document] = {
    'document': document,
    'percentage': percentage,
    'progress': '/body/DocFragment[12]',
    'device': 'KOReader',
    'device_id': 'kobo-1',
    'timestamp': DateTime.now().millisecondsSinceEpoch ~/ 1000 - 7200,
  };

  Future<void> _handle(HttpRequest request) async {
    final path = request.uri.path;
    final body = await utf8.decoder.bind(request).join();
    final response = request.response..headers.contentType = ContentType.json;
    if (down) {
      response.statusCode = 503;
    } else if (request.method == 'PUT' && path.endsWith('/syncs/progress')) {
      final update = (jsonDecode(body) as Map).cast<String, Object?>();
      pushes.add(update);
      positions[update['document']! as String] = {
        ...update,
        'timestamp': DateTime.now().millisecondsSinceEpoch ~/ 1000,
      };
      response.write(jsonEncode({'document': update['document'], 'timestamp': 0}));
    } else if (request.method == 'GET' && path.contains('/syncs/progress/')) {
      pulls++;
      response.write(jsonEncode(positions[path.split('/').last] ?? {}));
    } else if (request.method == 'POST' && path.endsWith('/plugin/page-stats')) {
      final books = (jsonDecode(body) as Map)['books'] as List;
      response.write(
        jsonEncode({
          'results': [
            for (final b in books) {'hash': b['hash'], 'accepted': (b['events'] as List).length, 'duplicates': 0},
          ],
          'unmatched': <String>[],
        }),
      );
    } else {
      response.statusCode = 404;
    }
    await response.close();
  }

  Future<void> close() => _server.close(force: true);
}
