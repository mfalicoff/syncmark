import 'dart:io';

import 'package:material_ui/material_ui.dart';

import '../theme.dart';

/// A book's cover: the cached BookOrbit cover at [path] when there is one, otherwise a colour
/// block with its initials.
class BookCover extends StatelessWidget {
  const BookCover({
    super.key,
    required this.title,
    required this.colorKey,
    this.path,
    this.width = 48,
    this.height = 66,
    this.radius = 10,
    this.initials = true,
  });

  final String title;
  final String colorKey;

  /// A cached cover image file (see `CoverLoader`).
  final String? path;
  final double? width;
  final double height;
  final double radius;

  /// Draw the initials on the generated cover (off for small swatches).
  final bool initials;

  Widget _generated() {
    final color = Palette.cover(colorKey);
    final letters = title
        .split(RegExp(r'\s+'))
        .where((w) => w.isNotEmpty && w[0].toUpperCase() == w[0] && RegExp(r'[A-Za-z]').hasMatch(w[0]))
        .take(2)
        .map((w) => w[0])
        .join();
    return Container(
      key: const Key('generated-cover'),
      width: width,
      height: height,
      alignment: Alignment.bottomLeft,
      padding: const EdgeInsets.fromLTRB(9, 0, 4, 8),
      decoration: BoxDecoration(color: color, borderRadius: BorderRadius.circular(radius)),
      child: initials
          ? Text(
              letters,
              style: geist(15, weight: FontWeight.w700, spacing: -0.3, color: Palette.background),
            )
          : null,
    );
  }

  @override
  Widget build(BuildContext context) {
    final path = this.path;
    return ExcludeSemantics(
      child: path == null
          ? _generated()
          : ClipRRect(
              borderRadius: BorderRadius.circular(radius),
              child: Image.file(
                File(path),
                key: const Key('cover-image'),
                width: width,
                height: height,
                fit: BoxFit.cover,
                // A file that went missing or does not decode: the generated cover instead.
                errorBuilder: (_, _, _) => _generated(),
              ),
            ),
    );
  }
}
