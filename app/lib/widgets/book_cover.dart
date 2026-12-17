import 'package:material_ui/material_ui.dart';

import '../theme.dart';

/// A book drawn as a colour block with its initials: BookOrbit's covers are not fetched.
class BookCover extends StatelessWidget {
  const BookCover({super.key, required this.title, required this.colorKey, this.width = 48, this.height = 66});

  final String title;
  final String colorKey;
  final double width;
  final double height;

  @override
  Widget build(BuildContext context) {
    final color = Palette.cover(colorKey);
    final initials = title
        .split(RegExp(r'\s+'))
        .where((w) => w.isNotEmpty && w[0].toUpperCase() == w[0] && RegExp(r'[A-Za-z]').hasMatch(w[0]))
        .take(2)
        .map((w) => w[0])
        .join();
    return ExcludeSemantics(
      child: Container(
        width: width,
        height: height,
        alignment: Alignment.bottomLeft,
        padding: const EdgeInsets.fromLTRB(9, 0, 4, 8),
        decoration: BoxDecoration(color: color, borderRadius: BorderRadius.circular(10)),
        child: Text(
          initials,
          style: geist(15, weight: FontWeight.w700, spacing: -0.3, color: Palette.background),
        ),
      ),
    );
  }
}
