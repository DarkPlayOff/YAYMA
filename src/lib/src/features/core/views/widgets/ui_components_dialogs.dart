part of 'ui_components.dart';

/// Shared application dialog shell: one shape, one title style and standard
/// dismiss buttons for every standard AlertDialog-based dialog.
///
/// Anything non-standard (custom positioning, bare Dialog hosts like login or
/// the account menu) stays on raw Dialog/AlertDialog deliberately.
class AppDialog extends StatelessWidget {
  /// Fully custom title (e.g. a row with a close button or tabs). Takes
  /// precedence over [title]/[titleIcon].
  final Widget? titleWidget;

  /// Plain-text title, rendered bold in [titleStyle] unless overridden.
  final String? title;

  /// Optional leading icon for the plain-text title row.
  final IconData? titleIcon;

  /// Style for the plain-text title. Defaults to bold onSurface.
  final TextStyle? titleStyle;

  final Widget? content;

  /// Constrains content width (replaces `SizedBox(width: ...)` wrappers).
  final double? contentWidth;

  final List<Widget>? actions;

  final EdgeInsetsGeometry? titlePadding;
  final EdgeInsetsGeometry? contentPadding;
  final EdgeInsetsGeometry? actionsPadding;
  final ShapeBorder? shape;
  final Color? surfaceTintColor;
  final bool scrollable;

  const AppDialog({
    super.key,
    this.titleWidget,
    this.title,
    this.titleIcon,
    this.titleStyle,
    this.content,
    this.contentWidth,
    this.actions,
    this.titlePadding,
    this.contentPadding,
    this.actionsPadding,
    this.shape,
    this.surfaceTintColor,
    this.scrollable = false,
  });

  /// The app-wide dialog shape. Used automatically; exposed for the rare
  /// dialog that needs the shape without the full shell.
  static ShapeBorder shapeOf(BuildContext context) {
    return RoundedRectangleBorder(
      borderRadius: BorderRadius.circular(AppRadius.xxl),
      side: BorderSide(
        color: Theme.of(context).colorScheme.onSurface.withValues(alpha: 0.1),
      ),
    );
  }

  /// Standard dismiss action with default button color.
  static Widget cancelButton(BuildContext context, [String label = 'Отмена']) {
    return M3ETextButton(
      onPressed: () => Navigator.pop(context),
      child: Text(label),
    );
  }

  /// Standard dismiss action in muted color.
  static Widget closeButton(BuildContext context, [String label = 'Закрыть']) {
    final cs = Theme.of(context).colorScheme;
    return M3ETextButton(
      onPressed: () => Navigator.pop(context),
      child: Text(label, style: TextStyle(color: cs.onSurfaceVariant)),
    );
  }

  @override
  Widget build(BuildContext context) {
    final cs = Theme.of(context).colorScheme;
    final titleText = title;

    var effectiveTitle = titleWidget;
    effectiveTitle ??= titleText != null
        ? Row(
            children: [
              if (titleIcon != null) ...[
                Icon(titleIcon, color: cs.onSurface),
                const SizedBox(width: 12),
              ],
              Expanded(
                child: Text(
                  titleText,
                  style:
                      titleStyle ??
                      TextStyle(
                        color: cs.onSurface,
                        fontWeight: FontWeight.bold,
                      ),
                ),
              ),
            ],
          )
        : null;

    var body = content;
    if (body != null && contentWidth != null) {
      body = SizedBox(width: contentWidth, child: body);
    }

    return AlertDialog(
      shape: shape ?? shapeOf(context),
      surfaceTintColor: surfaceTintColor,
      titlePadding: titlePadding,
      contentPadding: contentPadding,
      actionsPadding: actionsPadding,
      scrollable: scrollable,
      title: effectiveTitle,
      content: body,
      actions: actions,
    );
  }
}

/// Single-line text prompt in the app's dialog shell: title, one field,
/// cancel + confirm. Returns the trimmed text, or null when cancelled.
Future<String?> showTextPromptDialog(
  BuildContext context, {
  required String title,
  String hint = 'Название',
  String confirmLabel = 'Создать',
  String? initial,
  bool autofocus = false,
}) {
  return showDialog<String>(
    context: context,
    builder: (dialogContext) => _TextPromptDialog(
      title: title,
      hint: hint,
      confirmLabel: confirmLabel,
      initial: initial,
      autofocus: autofocus,
    ),
  ).then((value) => value?.trim());
}

/// Owns its [TextEditingController] so it is disposed with the dialog widget.
class _TextPromptDialog extends StatefulWidget {
  final String title;
  final String hint;
  final String confirmLabel;
  final String? initial;
  final bool autofocus;

  const _TextPromptDialog({
    required this.title,
    required this.hint,
    required this.confirmLabel,
    required this.initial,
    required this.autofocus,
  });

  @override
  State<_TextPromptDialog> createState() => _TextPromptDialogState();
}

class _TextPromptDialogState extends State<_TextPromptDialog> {
  late final TextEditingController _controller = TextEditingController(
    text: widget.initial,
  );

  @override
  void dispose() {
    _controller.dispose();
    super.dispose();
  }

  void _close([String? value]) => Navigator.of(context).pop<String>(value);

  @override
  Widget build(BuildContext context) {
    final cs = Theme.of(context).colorScheme;

    return AppDialog(
      title: widget.title,
      content: TextField(
        controller: _controller,
        autofocus: widget.autofocus,
        style: TextStyle(color: cs.onSurface),
        decoration: InputDecoration(
          hintText: widget.hint,
          hintStyle: TextStyle(color: cs.onSurface.withValues(alpha: 0.24)),
          filled: true,
          fillColor: cs.onSurface.withValues(alpha: 0.05),
          border: OutlineInputBorder(
            borderRadius: BorderRadius.circular(AppRadius.sm),
            borderSide: BorderSide.none,
          ),
        ),
        onSubmitted: _close,
      ),
      actions: [
        AppDialog.cancelButton(context),
        M3EFilledButton(
          onPressed: () => _close(_controller.text),
          child: Text(widget.confirmLabel),
        ),
      ],
    );
  }
}
