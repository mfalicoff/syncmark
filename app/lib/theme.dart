import 'package:material_ui/material_ui.dart';

/// SyncMark's look: dark, with lime for actions and progress, violet for the ebook's position
/// in BookOrbit, and orange for what needs attention.
abstract final class Palette {
  static const background = Color(0xFF0E0E12);
  static const surface = Color(0xFF1B1B22);
  static const surfaceHigh = Color(0xFF24242D);
  static const surfaceHighest = Color(0xFF2A2A34);
  static const outline = Color(0xFF3A3A46);
  static const text = Color(0xFFF4F4F6);
  static const muted = Color(0xFFA1A1AE);
  static const faint = Color(0xFF8A8A98);
  static const lime = Color(0xFFC6F432);
  static const limeText = Color(0xFFD7FF6B);
  static const limeTint = Color(0xFF2B3A12);
  static const violet = Color(0xFF9B8CFF);
  static const violetText = Color(0xFFB5ABFF);
  static const violetTint = Color(0xFF2A2540);
  static const orange = Color(0xFFFF8A4C);
  static const orangeText = Color(0xFFFFB48A);
  static const orangeTint = Color(0xFF3A2414);
  static const error = Color(0xFFFF6B6B);

  /// Cover colours for books, picked by a stable hash of the document id.
  static const covers = [lime, violet, orange, Color(0xFF4CC9F0), Color(0xFFF4F4F6), Color(0xFFFFD166)];

  static Color cover(String key) => covers[key.codeUnits.fold(0, (a, c) => (a * 31 + c) & 0x7fffffff) % covers.length];
}

/// Geist at [weight]: the font is variable, so the weight is also set on its wght axis.
TextStyle geist(double size, {FontWeight weight = FontWeight.w400, Color? color, double? height, double? spacing}) {
  return TextStyle(
    fontFamily: 'Geist',
    fontSize: size,
    fontWeight: weight,
    fontVariations: [FontVariation.weight(weight.value.toDouble())],
    color: color,
    height: height,
    letterSpacing: spacing,
  );
}

ThemeData syncMarkTheme() {
  const scheme = ColorScheme.dark(
    primary: Palette.lime,
    onPrimary: Palette.background,
    primaryContainer: Palette.limeTint,
    onPrimaryContainer: Palette.limeText,
    secondary: Palette.violet,
    onSecondary: Palette.background,
    tertiary: Palette.orange,
    onTertiary: Palette.background,
    error: Palette.error,
    onError: Palette.background,
    errorContainer: Color(0xFF3A1A1C),
    onErrorContainer: Color(0xFFFFB3B3),
    surface: Palette.background,
    onSurface: Palette.text,
    onSurfaceVariant: Palette.muted,
    surfaceContainerLowest: Palette.background,
    surfaceContainerLow: Palette.surface,
    surfaceContainer: Palette.surface,
    surfaceContainerHigh: Palette.surfaceHigh,
    surfaceContainerHighest: Palette.surfaceHighest,
    outline: Palette.outline,
    outlineVariant: Palette.surfaceHighest,
  );
  final text = TextTheme(
    displayLarge: geist(56, weight: FontWeight.w600, spacing: -2),
    headlineLarge: geist(34, weight: FontWeight.w600, spacing: -1.2, height: 1.08),
    headlineMedium: geist(26, weight: FontWeight.w600, spacing: -0.7, height: 1.15),
    headlineSmall: geist(22, weight: FontWeight.w600, spacing: -0.4),
    titleLarge: geist(20, weight: FontWeight.w600, spacing: -0.3),
    titleMedium: geist(16, weight: FontWeight.w600, spacing: -0.1),
    titleSmall: geist(14, weight: FontWeight.w600),
    bodyLarge: geist(16, height: 1.45),
    bodyMedium: geist(14, height: 1.45),
    bodySmall: geist(12, color: Palette.muted, height: 1.4),
    labelLarge: geist(16, weight: FontWeight.w600),
    labelMedium: geist(12, weight: FontWeight.w500, color: Palette.muted),
    labelSmall: geist(11, weight: FontWeight.w600, color: Palette.muted),
  ).apply(bodyColor: Palette.text, displayColor: Palette.text);
  const pill = StadiumBorder();
  return ThemeData(
    useMaterial3: true,
    brightness: Brightness.dark,
    colorScheme: scheme,
    scaffoldBackgroundColor: Palette.background,
    fontFamily: 'Geist',
    textTheme: text,
    appBarTheme: AppBarTheme(
      backgroundColor: Palette.background,
      surfaceTintColor: Colors.transparent,
      foregroundColor: Palette.text,
      elevation: 0,
      scrolledUnderElevation: 0,
      centerTitle: false,
      titleTextStyle: geist(17, weight: FontWeight.w600, color: Palette.text),
    ),
    filledButtonTheme: FilledButtonThemeData(
      style: FilledButton.styleFrom(
        backgroundColor: Palette.lime,
        foregroundColor: Palette.background,
        disabledBackgroundColor: Palette.surfaceHighest,
        disabledForegroundColor: Palette.faint,
        minimumSize: const Size.fromHeight(60),
        shape: pill,
        textStyle: geist(17, weight: FontWeight.w600),
      ),
    ),
    outlinedButtonTheme: OutlinedButtonThemeData(
      style: OutlinedButton.styleFrom(
        foregroundColor: Palette.text,
        backgroundColor: Palette.surface,
        side: BorderSide.none,
        minimumSize: const Size.fromHeight(56),
        shape: pill,
        textStyle: geist(15, weight: FontWeight.w500),
      ),
    ),
    textButtonTheme: TextButtonThemeData(
      style: TextButton.styleFrom(
        foregroundColor: Palette.limeText,
        textStyle: geist(15, weight: FontWeight.w600),
      ),
    ),
    iconButtonTheme: IconButtonThemeData(
      style: IconButton.styleFrom(
        backgroundColor: Palette.surface,
        foregroundColor: Palette.text,
        minimumSize: const Size(44, 44),
        shape: const CircleBorder(),
      ),
    ),
    inputDecorationTheme: InputDecorationTheme(
      filled: true,
      fillColor: Palette.surface,
      contentPadding: const EdgeInsets.fromLTRB(16, 14, 16, 14),
      labelStyle: geist(15, color: Palette.muted),
      floatingLabelStyle: geist(13, weight: FontWeight.w500, color: Palette.muted),
      hintStyle: geist(16, color: Palette.faint),
      helperStyle: geist(12, color: Palette.muted),
      border: OutlineInputBorder(borderRadius: BorderRadius.circular(20), borderSide: BorderSide.none),
      enabledBorder: OutlineInputBorder(borderRadius: BorderRadius.circular(20), borderSide: BorderSide.none),
      focusedBorder: OutlineInputBorder(
        borderRadius: BorderRadius.circular(20),
        borderSide: const BorderSide(color: Palette.lime, width: 1.5),
      ),
      errorBorder: OutlineInputBorder(
        borderRadius: BorderRadius.circular(20),
        borderSide: const BorderSide(color: Palette.error, width: 1.5),
      ),
    ),
    cardTheme: CardThemeData(
      color: Palette.surface,
      surfaceTintColor: Colors.transparent,
      elevation: 0,
      margin: EdgeInsets.zero,
      shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(24)),
    ),
    listTileTheme: ListTileThemeData(
      iconColor: Palette.muted,
      textColor: Palette.text,
      titleTextStyle: geist(16, weight: FontWeight.w500, color: Palette.text),
      subtitleTextStyle: geist(13, color: Palette.muted),
      shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(20)),
    ),
    switchTheme: SwitchThemeData(
      thumbColor: WidgetStateProperty.resolveWith(
        (s) => s.contains(WidgetState.selected) ? Palette.background : Palette.faint,
      ),
      trackColor: WidgetStateProperty.resolveWith(
        (s) => s.contains(WidgetState.selected) ? Palette.lime : Palette.surfaceHighest,
      ),
      trackOutlineColor: const WidgetStatePropertyAll(Colors.transparent),
    ),
    snackBarTheme: SnackBarThemeData(
      backgroundColor: Palette.surfaceHighest,
      contentTextStyle: geist(14, color: Palette.text),
      behavior: SnackBarBehavior.floating,
      shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(16)),
    ),
    dialogTheme: DialogThemeData(
      backgroundColor: Palette.surface,
      surfaceTintColor: Colors.transparent,
      shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(28)),
      titleTextStyle: geist(20, weight: FontWeight.w600, color: Palette.text),
    ),
    popupMenuTheme: PopupMenuThemeData(
      color: Palette.surfaceHigh,
      surfaceTintColor: Colors.transparent,
      shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(16)),
      textStyle: geist(15, color: Palette.text),
    ),
    dropdownMenuTheme: DropdownMenuThemeData(
      textStyle: geist(16, weight: FontWeight.w600, color: Palette.text),
    ),
    progressIndicatorTheme: const ProgressIndicatorThemeData(
      color: Palette.lime,
      linearTrackColor: Palette.surfaceHighest,
      circularTrackColor: Colors.transparent,
    ),
    dividerTheme: const DividerThemeData(color: Palette.surfaceHighest, thickness: 1),
  );
}
