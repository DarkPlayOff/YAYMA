import 'package:flutter/widgets.dart';
import 'package:signals_flutter/signals_flutter.dart';
import 'package:yayma/src/app/app_platform.dart';

enum AppSection {
  home,
  search,
  liked,
  playlists,
  album,
  artist,
  wave,
  playlist,
  account,
  yandexId,
}

@immutable
class NavState {
  final AppSection section;
  final String? id;

  const NavState(this.section, [this.id]);

  @override
  bool operator ==(Object other) =>
      identical(this, other) ||
      other is NavState &&
          runtimeType == other.runtimeType &&
          section == other.section &&
          id == other.id;

  @override
  int get hashCode => section.hashCode ^ (id?.hashCode ?? 0);
}

/// List of root sections (tabs). Android has no home tab: its full player
/// replaced the desktop home screen.
final List<AppSection> rootSections = List.unmodifiable([
  if (!AppPlatform.isMobile) AppSection.home,
  AppSection.search,
  AppSection.liked,
  AppSection.playlists,
  AppSection.account,
]);

/// Currently active root tab
final FlutterSignal<AppSection> currentRootSignal = signal<AppSection>(
  AppPlatform.isMobile ? AppSection.liked : AppSection.home,
);

/// Navigation stacks for each tab
final FlutterSignal<Map<AppSection, List<NavState>>> rootStacksSignal =
    signal<Map<AppSection, List<NavState>>>({
      for (var root in rootSections) root: [NavState(root)],
    });

/// Navbar auto-hide setting
final FlutterSignal<bool> autoHideNavbarSignal = signal<bool>(false);

/// Custom titlebar setting
final FlutterSignal<bool> customTitlebarSignal = signal<bool>(true);

/// Close to tray setting
final FlutterSignal<bool> closeToTraySignal = signal<bool>(true);

/// Computed current navigation stack
final FlutterComputed<List<NavState>> navStackSignal = computed(
  () =>
      rootStacksSignal()[currentRootSignal()] ??
      [NavState(currentRootSignal())],
  options: const ComputedOptions(name: 'navStackSignal'),
);

/// Back button availability signal
final FlutterComputed<bool> canGoBackSignal = computed(
  () => navStackSignal().length > 1,
  options: const ComputedOptions(name: 'canGoBackSignal'),
);

/// Top of the active tab stack
final FlutterComputed<NavState> currentNavStateSignal = computed(
  () => navStackSignal().last,
  options: const ComputedOptions(name: 'currentNavStateSignal'),
);

/// Pops back to [next] if it is already in [stack], otherwise pushes it.
/// Always returns a new unmodifiable list.
List<NavState> pushOrPopTo(List<NavState> stack, NavState next) {
  final existingIndex = stack.indexOf(next);
  return List.unmodifiable(
    existingIndex >= 0 ? stack.sublist(0, existingIndex + 1) : [...stack, next],
  );
}

/// Drops the top entry; no-op when [stack] has at most the root entry.
List<NavState> popStackTop(List<NavState> stack) => List.unmodifiable(
  stack.length <= 1 ? stack : stack.sublist(0, stack.length - 1),
);

/// Navigates to a new page
void navigateTo(AppSection section, [String? id]) {
  final newState = NavState(section, id);
  final activeRoot = currentRootSignal.value;

  // Handle root section clicks
  if (rootSections.contains(section) && id == null) {
    if (activeRoot == section) {
      // Reset stack to root if already active
      final newStacks = Map<AppSection, List<NavState>>.from(
        rootStacksSignal.value,
      );
      newStacks[section] = [NavState(section)];
      rootStacksSignal.value = newStacks;
    } else {
      currentRootSignal.value = section;
    }
    return;
  }

  // Regular push transition
  final currentStack =
      rootStacksSignal.value[activeRoot] ?? [NavState(activeRoot)];
  if (currentStack.last == newState) return;

  // The search field keeps focus under the pushed screen; drop it so the
  // keyboard closes and does not come back when the screen is popped.
  FocusManager.instance.primaryFocus?.unfocus();

  final newStacks = Map<AppSection, List<NavState>>.from(
    rootStacksSignal.value,
  );

  // Navigating to a screen that is already in this stack (artist -> album ->
  // artist) pops back to it instead of pushing a duplicate that can never be
  // reached again.
  newStacks[activeRoot] = pushOrPopTo(currentStack, newState);
  rootStacksSignal.value = newStacks;
}

/// Resets every tab to its root screen. Used on logout so the next account
/// does not land on the previous one's album or playlist.
void resetNavigation() {
  currentRootSignal.value = AppPlatform.isMobile
      ? AppSection.liked
      : AppSection.home;
  rootStacksSignal.value = {
    for (final root in rootSections) root: [NavState(root)],
  };
}

/// Returns to the previous page (Pop)
void goBack() {
  final activeRoot = currentRootSignal.value;
  final currentStack = rootStacksSignal.value[activeRoot] ?? [];
  if (currentStack.length <= 1) return;

  final newStacks = Map<AppSection, List<NavState>>.from(
    rootStacksSignal.value,
  );
  newStacks[activeRoot] = popStackTop(currentStack);
  rootStacksSignal.value = newStacks;
}

void setSection(AppSection section) {
  // Home does not exist on Android; keep the current tab instead of
  // switching to a section without a root stack.
  if (section == AppSection.home && !rootSections.contains(section)) return;
  navigateTo(section);
}

/// Counter of refresh requests for the current screen. The desktop
/// refresh button (below the back button) only increments it — each
/// screen subscribes on its own and reloads itself when visible.
final FlutterSignal<int> refreshRequestSignal = signal<int>(0);

void requestGlobalRefresh() => refreshRequestSignal.value++;
