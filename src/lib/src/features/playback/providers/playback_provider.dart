/// Playback signals, engine lifecycle, and user settings for playback.
/// This file: settings signals (quality, crossfade, EQ, devices).
/// Parts: state (player/derived signals), lifecycle (init/dispose/effects).
library;

import 'dart:async';
import 'dart:typed_data';

import 'package:flutter/foundation.dart' show listEquals;
import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';
import 'package:signals_flutter/signals_flutter.dart';
import 'package:yayma/src/app/app_platform.dart';
import 'package:yayma/src/app/session.dart';
import 'package:yayma/src/features/core/providers/download_provider.dart';
import 'package:yayma/src/features/core/providers/notification_provider.dart';
import 'package:yayma/src/features/core/providers/visual_effects_provider.dart';
import 'package:yayma/src/features/core/services/app_error.dart';
import 'package:yayma/src/features/core/services/debouncer.dart';
import 'package:yayma/src/features/core/services/rust_bridge.dart';
import 'package:yayma/src/features/core/theme/app_theme.dart';
import 'package:yayma/src/features/playback/theme/cover_palette.dart';
import 'package:yayma/src/features/rooms/providers/room_provider.dart';
import 'package:yayma/src/rust/lib.dart';
import 'package:yayma/src/rust_models.dart';

// Actions live in their own library; re-exported so existing importers of
// this file keep seeing `PlaybackController` without an extra import.
export 'playback_controller.dart';

part 'playback_provider_state.dart';
part 'playback_provider_lifecycle.dart';

final FlutterSignal<AudioQuality> audioQualitySignal = signal<AudioQuality>(
  AudioQuality.normal,
);

/// Crossfade toggle: on = fixed-length overlap between tracks, off = strict
/// gapless transition without overlap. Mirrors the persisted Rust setting;
/// the audio engine reads the same value through its own signals.
final FlutterSignal<bool> crossfadeEnabledSignal = signal(true);

/// "Меньше ИИ": ask Yandex for fewer AI-generated tracks in recommendations.
final FlutterSignal<bool> aiContentReductionSignal = signal(false);

/// FckCensor: automatic uncensored substitutions (remote list + manual).
final FlutterSignal<bool> fckEnabledSignal = signal(true);

/// FckCensor lite mode: only audio replacements apply, no metadata patches.
final FlutterSignal<bool> fckLiteModeSignal = signal(false);

// Signal for audio output devices
final FlutterSignal<List<AudioDeviceDto>> audioDevicesSignal =
    signal<List<AudioDeviceDto>>([]);
final FlutterSignal<String?> selectedAudioDeviceSignal = signal<String?>(null);

Future<void> refreshAudioDevices() async {
  final ctx = appContextSignal.value;
  if (ctx == null) return;
  audioDevicesSignal.value = await ctx.getAudioDevices();
}

Future<void> setAudioDevice(String? deviceId) async {
  // Mirrors the Rust side, which commits its selection only after the
  // engine switch succeeds: write the signal after the call, not before,
  // so the menu never claims a device the engine did not accept.
  final ok = await runRustAction(
    (ctx) => ctx.setAudioDevice(deviceId: deviceId),
  );
  if (ok) {
    selectedAudioDeviceSignal.value = deviceId;
  }
}

final FlutterSignal<EqualizerDto?> equalizerSignal = signal<EqualizerDto?>(
  null,
);
final FlutterSignal<List<AudioEffectDto>> audioEffectsSignal =
    signal<List<AudioEffectDto>>([]);

Future<void> refreshEqualizer() async {
  final eq = await runRustFetch<EqualizerDto>((ctx) => ctx.getEqualizer());
  if (eq != null) equalizerSignal.value = eq;
}

Future<void> refreshAudioEffects() async {
  final effects = await runRustFetch<List<AudioEffectDto>>(
    (ctx) => ctx.getAudioEffects(),
  );
  if (effects != null) audioEffectsSignal.value = effects;
}
