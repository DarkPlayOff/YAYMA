part of 'navigation_bar.dart';

class _AccountButton extends SignalWidget {
  final VoidCallback onOpened;
  final VoidCallback onClosed;

  const _AccountButton({required this.onOpened, required this.onClosed});

  @override
  Widget build(BuildContext context) {
    final cs = Theme.of(context).colorScheme;
    final account = accountSignal.value;
    if (account == null) return const SizedBox();

    return InkWell(
      onTap: () async {
        onOpened();
        if (AppPlatform.isMobile) {
          await showAppBottomSheet<void>(
            context: context,
            builder: (context) => _AccountMenuContent(account: account),
          );
        } else {
          await showDialog<void>(
            context: context,
            barrierColor: Colors.black54,
            builder: (context) => _AccountMenuDialog(account: account),
          );
        }
        onClosed();
      },
      borderRadius: BorderRadius.circular(AppRadius.lg),
      child: Container(
        padding: const EdgeInsets.all(2),
        decoration: BoxDecoration(
          shape: BoxShape.circle,
          gradient: account.hasPlus
              ? LinearGradient(
                  colors: [
                    Colors.purple,
                    Colors.orange,
                    Theme.of(context).colorScheme.primary,
                  ],
                  begin: Alignment.topLeft,
                  end: Alignment.bottomRight,
                )
              : null,
          border: account.hasPlus
              ? null
              : Border.all(color: cs.onSurface.withValues(alpha: 0.1)),
        ),
        child: Container(
          padding: const EdgeInsets.all(2),
          decoration: const BoxDecoration(
            color: Colors.black,
            shape: BoxShape.circle,
          ),
          child: ClipOval(
            child: account.avatarUrl != null
                ? RustCachedImage(
                    imageUrl: account.avatarUrl,
                    width: 36,
                    height: 36,
                    errorWidget: Icon(
                      Icons.person_rounded,
                      size: 20,
                      color: cs.onSurfaceVariant,
                    ),
                  )
                : Icon(
                    Icons.person_rounded,
                    size: 20,
                    color: cs.onSurfaceVariant,
                  ),
          ),
        ),
      ),
    );
  }
}

class _AccountMenuDialog extends StatelessWidget {
  final UserAccountDto account;

  const _AccountMenuDialog({required this.account});

  @override
  Widget build(BuildContext context) {
    final isNarrow = context.isNarrow;

    return Dialog(
      alignment: isNarrow ? Alignment.bottomCenter : Alignment.centerLeft,
      insetPadding: isNarrow
          ? const EdgeInsets.symmetric(horizontal: 16, vertical: 24)
          : const EdgeInsets.only(left: 96),
      shape: RoundedRectangleBorder(
        borderRadius: BorderRadius.circular(AppRadius.xxl),
      ),
      child: SizedBox(
        width: isNarrow ? double.infinity : 320,
        child: _AccountMenuContent(account: account),
      ),
    );
  }
}

/// Avatar header + account actions. Shared by the desktop dialog and the
/// Android sheet so both stay in sync.
class _AccountMenuContent extends StatelessWidget {
  final UserAccountDto account;

  const _AccountMenuContent({required this.account});

  @override
  Widget build(BuildContext context) {
    final cs = Theme.of(context).colorScheme;

    return Padding(
      padding: const EdgeInsets.all(24),
      child: Column(
        mainAxisSize: MainAxisSize.min,
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Row(
            children: [
              Container(
                padding: const EdgeInsets.all(3),
                decoration: BoxDecoration(
                  shape: BoxShape.circle,
                  gradient: account.hasPlus
                      ? LinearGradient(
                          colors: [
                            Colors.purple,
                            Colors.orange,
                            Theme.of(context).colorScheme.primary,
                          ],
                          begin: Alignment.topLeft,
                          end: Alignment.bottomRight,
                        )
                      : null,
                  border: account.hasPlus
                      ? null
                      : Border.all(color: cs.onSurface.withValues(alpha: 0.1)),
                ),
                child: Container(
                  padding: const EdgeInsets.all(2),
                  decoration: const BoxDecoration(
                    color: Colors.black,
                    shape: BoxShape.circle,
                  ),
                  child: ClipOval(
                    child: account.avatarUrl != null
                        ? RustCachedImage(
                            imageUrl: account.avatarUrl,
                            width: 64,
                            height: 64,
                            errorWidget: Icon(
                              Icons.person_rounded,
                              size: 32,
                              color: cs.onSurfaceVariant,
                            ),
                          )
                        : Icon(
                            Icons.person_rounded,
                            size: 32,
                            color: cs.onSurfaceVariant,
                          ),
                  ),
                ),
              ),
              const SizedBox(width: 16),
              Expanded(
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  mainAxisSize: MainAxisSize.min,
                  children: [
                    Text(
                      account.displayName ?? account.fullName ?? account.login,
                      style: TextStyle(
                        fontSize: 20,
                        fontWeight: FontWeight.bold,
                        color: cs.onSurface,
                      ),
                      overflow: TextOverflow.ellipsis,
                    ),
                    Text(
                      account.login,
                      style: TextStyle(
                        color: cs.onSurfaceVariant,
                        fontSize: 13,
                      ),
                      overflow: TextOverflow.ellipsis,
                    ),
                  ],
                ),
              ),
              IconButton(
                onPressed: () => Navigator.pop(context),
                icon: Icon(Icons.close, color: cs.onSurfaceVariant, size: 20),
              ),
            ],
          ),
          const SizedBox(height: 24),
          _MenuTile(
            icon: Icons.badge_outlined,
            title: 'Управление аккаунтом',
            onTap: () {
              Navigator.pop(context);
              if (AppPlatform.isMobile) {
                Navigator.push<YandexIdView>(
                  context,
                  MaterialPageRoute<YandexIdView>(
                    fullscreenDialog: true,
                    builder: (_) => const YandexIdView(fullscreen: true),
                  ),
                );
              } else {
                setSection(AppSection.yandexId);
              }
            },
          ),
          _MenuTile(
            icon: Icons.settings_outlined,
            title: 'Настройки',
            onTap: () {
              Navigator.pop(context);
              setSection(AppSection.account);
            },
          ),

          Divider(color: cs.onSurface.withValues(alpha: 0.1), height: 40),

          _MenuTile(
            icon: Icons.logout_rounded,
            title: 'Выйти из аккаунта',
            onTap: () {
              unawaited(AppInit.logout());
              Navigator.pop(context);
            },
          ),
        ],
      ),
    );
  }
}

class _MenuTile extends StatelessWidget {
  final IconData icon;
  final String title;
  final VoidCallback? onTap;

  const _MenuTile({required this.icon, required this.title, this.onTap});

  @override
  Widget build(BuildContext context) {
    final cs = Theme.of(context).colorScheme;
    return InkWell(
      onTap: onTap ?? () {},
      borderRadius: BorderRadius.circular(AppRadius.sm),
      child: Container(
        padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 8),
        decoration: BoxDecoration(
          color: Colors.transparent,
          borderRadius: BorderRadius.circular(AppRadius.sm),
        ),
        child: Row(
          children: [
            Icon(icon, color: cs.onSurface, size: 24),
            const SizedBox(width: 16),
            Expanded(
              child: Text(
                title,
                style: TextStyle(fontSize: 15, color: cs.onSurface),
              ),
            ),
          ],
        ),
      ),
    );
  }
}

class _NavIcon extends StatefulWidget {
  final IconData icon;
  final String label;
  final double maxLabelWidth;
  final bool isSelected;
  final VoidCallback onTap;
  final bool isNarrow;

  const _NavIcon({
    required this.icon,
    required this.label,
    required this.maxLabelWidth,
    required this.isSelected,
    required this.onTap,
    this.isNarrow = false,
  });

  @override
  State<_NavIcon> createState() => _NavIconState();
}

class _NavIconState extends State<_NavIcon> with TickerProviderStateMixin {
  // Material 3 Expressive motion tokens, same split as Compose: size and
  // position run on the spatial spring (it overshoots), colour and alpha on a
  // critically damped one (they must not). See ExpressiveMotionTokens.
  static const _spatialSpring = SpringDescription(
    mass: 1,
    stiffness: 380,
    damping: 31.2, // 2 * 0.8 * sqrt(380)
  );
  static const _effectsSpring = SpringDescription(
    mass: 1,
    stiffness: 1600,
    damping: 80, // 2 * 1.0 * sqrt(1600)
  );

  late final _spatial = AnimationController.unbounded(
    vsync: this,
    value: widget.isSelected ? 1 : 0,
  );
  late final _effects = AnimationController.unbounded(
    vsync: this,
    value: widget.isSelected ? 1 : 0,
  );
  late final _progress = Listenable.merge([_spatial, _effects]);

  void _settle(AnimationController controller, SpringDescription spring) {
    final target = widget.isSelected ? 1.0 : 0.0;
    // Interrupting keeps the current velocity, like animate*AsState does.
    unawaited(
      controller
          .animateWith(
            SpringSimulation(
              spring,
              controller.value,
              target,
              controller.velocity,
            ),
          )
          // A spring only approaches the target; land exactly, as Compose does.
          .whenComplete(() {
            if (!controller.isAnimating) controller.value = target;
          }),
    );
  }

  @override
  void didUpdateWidget(_NavIcon oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.isSelected == widget.isSelected) return;
    _settle(_spatial, _spatialSpring);
    _settle(_effects, _effectsSpring);
  }

  @override
  void dispose() {
    _spatial.dispose();
    _effects.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    // The flying label is the Android bottom bar treatment; the desktop rail
    // (and narrow desktop windows) stay icon-only.
    final labelsInline =
        widget.isNarrow && Theme.of(context).platform == TargetPlatform.android;
    final pill = AnimatedBuilder(
      animation: _progress,
      builder: (context, _) {
        final scheme = Theme.of(context).colorScheme;
        // Layout stops at the target so the hugging bar cannot overflow; the
        // spatial spring's overshoot stays visible in the shape.
        final t = _spatial.value.clamp(0.0, 1.0);
        final e = _effects.value.clamp(0.0, 1.0);
        final color = Color.lerp(
          scheme.onSurface.withValues(alpha: 0.38),
          scheme.primary,
          e,
        )!;
        final iconButton = SizedBox(
          width: 48,
          height: 48,
          child: IconButton(
            onPressed: widget.onTap,
            // On the phone the pill itself is the touch feedback; the ink
            // splash would paint a second, mismatched highlight over it.
            style: labelsInline
                ? IconButton.styleFrom(
                    splashFactory: NoSplash.splashFactory,
                    overlayColor: Colors.transparent,
                  )
                : null,
            icon: Icon(widget.icon, color: color, size: 28),
          ),
        );
        return Container(
          width: widget.isNarrow ? null : 48,
          height: 48,
          decoration: BoxDecoration(
            color: scheme.primary.withValues(alpha: 0.18 * e),
            // 24 is half the pill height, i.e. a full capsule: AppRadius.full
            // would saturate on the first frame and snap.
            borderRadius: BorderRadius.circular(14 + 10 * _spatial.value),
            border: Border.all(
              color: scheme.primary.withValues(alpha: 0.35 * e),
            ),
          ),
          child: labelsInline
              ? Row(
                  mainAxisSize: MainAxisSize.min,
                  children: [
                    iconButton,
                    Flexible(
                      // Always in the tree so it can slide back in: Compose
                      // never fades this label, it only reveals it.
                      child: ClipRect(
                        child: Align(
                          alignment: Alignment.centerLeft,
                          widthFactor: t,
                          child: Padding(
                            padding: const EdgeInsets.only(right: 16),
                            child: ConstrainedBox(
                              constraints: BoxConstraints(
                                maxWidth: widget.maxLabelWidth,
                              ),
                              child: Text(
                                widget.label,
                                maxLines: 1,
                                overflow: TextOverflow.ellipsis,
                                style: TextStyle(
                                  fontSize: 14,
                                  fontWeight: FontWeight.w600,
                                  color: color,
                                ),
                              ),
                            ),
                          ),
                        ),
                      ),
                    ),
                  ],
                )
              : iconButton,
        );
      },
    );

    return Padding(
      padding: EdgeInsets.symmetric(
        vertical: widget.isNarrow ? 0 : 4,
        horizontal: widget.isNarrow ? 4 : 0,
      ),
      child: widget.isNarrow
          ? pill
          : Transform.scale(scale: 1 + 0.12 * _spatial.value, child: pill),
    );
  }
}
