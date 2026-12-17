import 'package:material_ui/material_ui.dart';

import '../theme.dart';

/// A filled tile with its [label] inside, above [child] (a borderless field), outlined in lime
/// while anything in it has focus.
class FieldTile extends StatefulWidget {
  const FieldTile({
    super.key,
    required this.label,
    required this.child,
    this.trailing,
    this.color = Palette.surface,
    this.radius = 20,
  });

  final String label;
  final Widget child;
  final Widget? trailing;
  final Color color;
  final double radius;

  /// Decoration for a field inside a tile: no border, fill or padding of its own.
  static InputDecoration bare({String? hint}) => InputDecoration(
    hintText: hint,
    hintStyle: geist(16, color: Palette.faint),
    isCollapsed: true,
    filled: false,
    contentPadding: EdgeInsets.zero,
    border: InputBorder.none,
    enabledBorder: InputBorder.none,
    focusedBorder: InputBorder.none,
  );

  @override
  State<FieldTile> createState() => _FieldTileState();
}

class _FieldTileState extends State<FieldTile> {
  bool _focused = false;

  @override
  Widget build(BuildContext context) {
    return Focus(
      canRequestFocus: false,
      skipTraversal: true,
      onFocusChange: (f) => setState(() => _focused = f),
      child: AnimatedContainer(
        duration: const Duration(milliseconds: 120),
        padding: EdgeInsets.fromLTRB(16, 12, widget.trailing == null ? 16 : 6, 12),
        decoration: BoxDecoration(
          color: widget.color,
          borderRadius: BorderRadius.circular(widget.radius),
          border: Border.all(color: _focused ? Palette.lime : Colors.transparent, width: 1.5),
        ),
        child: Row(
          children: [
            Expanded(
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                mainAxisSize: MainAxisSize.min,
                children: [
                  Text(
                    widget.label,
                    style: geist(12, weight: FontWeight.w500, color: Palette.muted),
                  ),
                  const SizedBox(height: 4),
                  widget.child,
                ],
              ),
            ),
            if (widget.trailing != null) ...[const SizedBox(width: 8), widget.trailing!],
          ],
        ),
      ),
    );
  }
}
