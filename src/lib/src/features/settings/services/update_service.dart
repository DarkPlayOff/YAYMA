import 'dart:convert';
import 'dart:io';

import 'package:flutter/services.dart';
import 'package:path_provider/path_provider.dart';
import 'package:yayma/src/app/app_platform.dart';
import 'package:yayma/src/features/core/services/app_logger.dart';
import 'package:yayma/src/rust/api/updates.dart' as updates;
import 'package:yayma/src/rust_models.dart' show AppUpdateInfoDto;

typedef AppUpdateInfo = AppUpdateInfoDto;

/// Called with a progress value in the `0..1` range, or `null` when the total
/// size is unknown.
typedef DownloadProgressCallback = void Function(double? progress);

/// A release asset (Android APK or Windows installer) with its download URL.
class UpdateAsset {
  final String name;
  final Uri url;
  final int size;

  const UpdateAsset({
    required this.name,
    required this.url,
    required this.size,
  });
}

/// A failure with a message that is safe to show to the user directly.
class UpdateException implements Exception {
  final String message;

  const UpdateException(this.message);

  @override
  String toString() => message;
}

class UpdateService {
  static const _updaterChannel = MethodChannel(
    'io.github.darkplayoff.yayma/updater',
  );

  static Future<AppUpdateInfo?> checkForUpdates() async {
    try {
      return await updates.checkForUpdates();
    } on Object catch (e) {
      appLog(AppLogLevel.warn, 'update check failed: $e');
      return null;
    }
  }

  /// ABIs supported by the device, most preferred first.
  static Future<List<String>> _supportedAbis() async {
    if (!AppPlatform.supportsSelfUpdate) return const [];
    try {
      final abis = await _updaterChannel.invokeMethod<List<Object?>>(
        'getSupportedAbis',
      );
      return abis?.whereType<String>().toList() ?? const [];
    } on Object {
      return const [];
    }
  }

  /// Whether the app is allowed to install packages (Android only).
  static Future<bool> canInstallPackages() async {
    if (!AppPlatform.supportsSelfUpdate) return false;
    try {
      return await _updaterChannel.invokeMethod<bool>('canInstallPackages') ??
          false;
    } on Object {
      return false;
    }
  }

  /// Opens the system "install unknown apps" settings for this package so the
  /// user can grant the install permission.
  static Future<void> requestInstallPermission() async {
    if (!AppPlatform.supportsSelfUpdate) return;
    try {
      await _updaterChannel.invokeMethod<void>('requestInstallPermission');
    } on Object {
      // Ignore — some ROMs don't expose this screen.
    }
  }

  /// Launches the system package installer for the downloaded APK.
  static Future<void> installApk(String path) async {
    await _updaterChannel.invokeMethod<void>('installApk', {'path': path});
  }

  /// Removes any update file left over from a previous download. Called at
  /// startup so a finished/partial download never lingers in the cache.
  static Future<void> cleanupDownloadedApk() async {
    try {
      final dir = await getTemporaryDirectory();
      for (final name in const [
        'yayma-update.apk',
        'yayma-update-setup.exe',
        'yayma-update.zip',
        'yayma-update.ps1',
      ]) {
        final file = File('${dir.path}/$name');
        if (file.existsSync()) {
          await file.delete();
        }
      }
    } on Object {
      // Best-effort only.
    }
  }

  /// Single-quotes [value] for PowerShell: a literal `'` inside a
  /// single-quoted PS string is escaped by doubling it.
  static String psSingleQuote(String value) =>
      "'${value.replaceAll("'", "''")}'";

  static bool isApkAssetName(String name) =>
      name.toLowerCase().endsWith('.apk');

  static bool isWindowsPortableAssetName(String name) {
    final lower = name.toLowerCase();
    return lower.contains('windows-x64') && lower.endsWith('.zip');
  }

  static bool isWindowsInstallerAssetName(String name) {
    final lower = name.toLowerCase();
    return lower.contains('windows-setup') && lower.endsWith('.exe');
  }

  /// Prefers an x64 asset when several match; [assets] must be non-empty.
  static UpdateAsset pickPreferredAsset(List<UpdateAsset> assets) =>
      assets.firstWhere(
        (asset) => asset.name.toLowerCase().contains('x64'),
        orElse: () => assets.first,
      );

  static (String repo, String tag) releaseRepoTag(AppUpdateInfo info) {
    final segments = Uri.parse(info.url).pathSegments;
    if (segments.length < 2) {
      throw const UpdateException('Не удалось определить релиз обновления.');
    }
    final repo = '${segments[0]}/${segments[1]}';
    final tagIndex = segments.indexOf('tag');
    final tag = (tagIndex >= 0 && tagIndex + 1 < segments.length)
        ? segments[tagIndex + 1]
        : info.latestVersion;
    return (repo, tag);
  }

  /// Resolves the release APK that matches this device's ABI. Throws an
  /// [UpdateException] with a user-facing message when it can't be resolved.
  static Future<UpdateAsset> resolveApkAsset(AppUpdateInfo info) async {
    final (repo, tag) = releaseRepoTag(info);

    final assets = await _fetchReleaseAssets(repo, tag, isApkAssetName);
    if (assets.isEmpty) {
      throw const UpdateException('В релизе не найдено файлов APK.');
    }

    final abis = await _supportedAbis();
    for (final abi in abis) {
      final needle = abi.toLowerCase();
      for (final asset in assets) {
        if (asset.name.toLowerCase().contains(needle)) return asset;
      }
    }
    throw const UpdateException(
      'Не найдено сборки, совместимой с этим устройством.',
    );
  }

  /// Whether this Windows build came from the portable zip (no Inno
  /// uninstaller next to the exe) rather than the setup installer.
  static bool get isPortableInstall {
    if (!AppPlatform.isWindows) return false;
    final exeDir = File(Platform.resolvedExecutable).parent.path;
    return !File('$exeDir\\unins000.exe').existsSync();
  }

  /// Resolves the Windows portable zip asset of the release
  /// (`yayma-windows-x64-<version>.zip`).
  static Future<UpdateAsset> resolveWindowsPortableAsset(
    AppUpdateInfo info,
  ) async {
    final (repo, tag) = releaseRepoTag(info);
    final assets = await _fetchReleaseAssets(
      repo,
      tag,
      isWindowsPortableAssetName,
    );
    if (assets.isEmpty) {
      throw const UpdateException(
        'В релизе не найден портативный архив для Windows.',
      );
    }
    return pickPreferredAsset(assets);
  }

  /// Resolves the Windows Inno Setup installer asset of the release
  /// (`yayma-windows-setup-<version>.exe`, see packaging/windows/yayma.iss).
  static Future<UpdateAsset> resolveWindowsInstallerAsset(
    AppUpdateInfo info,
  ) async {
    final (repo, tag) = releaseRepoTag(info);
    final assets = await _fetchReleaseAssets(
      repo,
      tag,
      isWindowsInstallerAssetName,
    );
    if (assets.isEmpty) {
      throw const UpdateException('В релизе не найден установщик для Windows.');
    }
    return pickPreferredAsset(assets);
  }

  static Future<List<UpdateAsset>> _fetchReleaseAssets(
    String repo,
    String tag,
    bool Function(String lowerName) accept,
  ) async {
    final client = HttpClient()
      ..connectionTimeout = const Duration(seconds: 15);
    try {
      final request = await client.getUrl(
        Uri.parse('https://api.github.com/repos/$repo/releases/tags/$tag'),
      );
      request.headers.set('Accept', 'application/vnd.github.v3+json');
      request.headers.set('User-Agent', 'yayma-app');
      final response = await request.close();
      if (response.statusCode != 200) {
        throw UpdateException(
          response.statusCode == 403
              ? 'GitHub временно ограничил запросы. Попробуйте позже.'
              : 'Не удалось получить данные о релизе (HTTP ${response.statusCode}).',
        );
      }
      final body = await response.transform(utf8.decoder).join();
      final decoded = jsonDecode(body);
      if (decoded is! Map<String, dynamic>) return const [];
      final rawAssets = decoded['assets'];
      if (rawAssets is! List) return const [];

      final result = <UpdateAsset>[];
      for (final raw in rawAssets) {
        if (raw is! Map<String, dynamic>) continue;
        final name = raw['name'];
        final url = raw['browser_download_url'];
        if (name is! String || url is! String || !accept(name.toLowerCase())) {
          continue;
        }
        result.add(
          UpdateAsset(
            name: name,
            url: Uri.parse(url),
            size: raw['size'] is int ? raw['size'] as int : 0,
          ),
        );
      }
      return result;
    } on UpdateException {
      rethrow;
    } on Object {
      throw const UpdateException(
        'Не удалось связаться с GitHub. Проверьте подключение к интернету.',
      );
    } finally {
      client.close();
    }
  }

  /// Downloads [asset] into the temporary directory as [fileName],
  /// reporting progress via [onProgress]. Throws on failure.
  static Future<File> downloadUpdateFile(
    UpdateAsset asset,
    String fileName, {
    DownloadProgressCallback? onProgress,
  }) async {
    final client = HttpClient()
      ..connectionTimeout = const Duration(seconds: 15);
    try {
      final request = await client.getUrl(asset.url);
      request.headers.set('User-Agent', 'yayma-app');
      final response = await request.close();
      if (response.statusCode != 200) {
        throw HttpException('HTTP ${response.statusCode}');
      }

      final dir = await getTemporaryDirectory();
      final file = File('${dir.path}/$fileName');
      if (file.existsSync()) {
        await file.delete();
      }

      final sink = file.openWrite();
      try {
        final total = response.contentLength > 0
            ? response.contentLength
            : asset.size;
        var received = 0;
        // A stalled transfer would otherwise keep the progress dialog up
        // forever: no chunk for 30 s aborts the download.
        await for (final chunk in response.timeout(
          const Duration(seconds: 30),
        )) {
          sink.add(chunk);
          received += chunk.length;
          onProgress?.call(total > 0 ? (received / total).clamp(0, 1) : null);
        }
        // A cleanly-closed but truncated body must not reach the installer.
        if (total > 0 && received != total) {
          throw HttpException(
            'Downloaded update is incomplete ($received of $total bytes)',
          );
        }
        await sink.flush();
        await sink.close();
      } on Object {
        await sink.close();
        if (file.existsSync()) {
          try {
            await file.delete();
          } on Object {
            // Best-effort cleanup of the partial download.
          }
        }
        rethrow;
      }
      onProgress?.call(1);
      return file;
    } finally {
      client.close();
    }
  }

  /// Launches the downloaded Inno Setup installer silently via a
  /// PowerShell helper that waits for Setup to finish (Setup may raise a
  /// UAC prompt and closes this app via /FORCECLOSEAPPLICATIONS, so we
  /// cannot wait for it ourselves). The helper relaunches the app after
  /// Setup finishes whether it succeeded or not: Setup's postinstall Run
  /// entry does not launch the app in silent mode, and a duplicate launch
  /// is harmless (the single-instance mutex just foregrounds the window).
  static Future<void> installWindowsUpdate(String path) async {
    if (!AppPlatform.isWindows) return;
    final exeFile = File(Platform.resolvedExecutable);
    final tempDir = await getTemporaryDirectory();
    final scriptPath = '${tempDir.path}\\yayma-update.ps1';
    final script =
        '''
\$ErrorActionPreference = 'Stop'
try {
  Start-Process -FilePath ${psSingleQuote(path)} -ArgumentList '/VERYSILENT', '/SUPPRESSMSGBOXES', '/FORCECLOSEAPPLICATIONS', '/NORESTART' -Wait
} catch {
}
Start-Process -FilePath ${psSingleQuote(exeFile.path)} -WorkingDirectory ${psSingleQuote(exeFile.parent.path)}
''';
    await File(scriptPath).writeAsString(script);
    // Normal, not detached mode: detached PowerShell dies on spawn.
    await Process.start('powershell.exe', [
      '-NoProfile',
      '-ExecutionPolicy',
      'Bypass',
      '-WindowStyle',
      'Hidden',
      '-File',
      scriptPath,
    ]);
    // Give the helper a moment to start before exiting so Setup's file
    // replacement is not racing our own shutdown.
    await Future<void>.delayed(const Duration(milliseconds: 500));
    exit(0);
  }

  /// Portable-zip update: hands off to a PowerShell helper that waits for
  /// this process to exit, unpacks the zip over the install directory and
  /// relaunches the app. App data lives in the support dir, not next to
  /// the exe, so replacing the binaries loses nothing.
  static Future<void> installPortableUpdate(String zipPath) async {
    if (!AppPlatform.isWindows) return;
    final exeFile = File(Platform.resolvedExecutable);
    final exeDir = exeFile.parent.path;
    final tempDir = await getTemporaryDirectory();
    final extractDir = '${tempDir.path}\\yayma-update-extract';
    final scriptPath = '${tempDir.path}\\yayma-update.ps1';
    // Absolute System32 tar: bare `tar` can resolve to GNU tar (Git in
    // PATH), which fails on zip; a nonzero exit throws so a partial
    // extract is never copied over the install. The relaunch sits outside
    // the try: if unpacking/copying fails the old binaries are still in
    // place, and the app has already exited, so it must come back up
    // either way instead of dying silently. The helper is spawned in
    // normal (not detached) mode: detached PowerShell dies on spawn.
    final script =
        '''
\$ErrorActionPreference = 'Stop'
try {
  for (\$i = 0; \$i -lt 150; \$i++) {
    if (-not (Get-Process -Name yayma -ErrorAction SilentlyContinue)) { break }
    Start-Sleep -Milliseconds 200
  }
  if (Test-Path -LiteralPath ${psSingleQuote(extractDir)}) {
    Remove-Item -Recurse -Force -LiteralPath ${psSingleQuote(extractDir)}
  }
  New-Item -ItemType Directory -Force -Path ${psSingleQuote(extractDir)} | Out-Null
  & "\$env:SystemRoot\\System32\\tar.exe" -xf ${psSingleQuote(zipPath)} -C ${psSingleQuote(extractDir)}
  if (\$LASTEXITCODE -ne 0) { throw 'tar failed' }
  Copy-Item -Recurse -Force -Path '${extractDir.replaceAll("'", "''")}\\*' -Destination ${psSingleQuote(exeDir)}
} catch {
}
try { Remove-Item -Recurse -Force -LiteralPath ${psSingleQuote(extractDir)} } catch {}
try { Remove-Item -Force -LiteralPath ${psSingleQuote(zipPath)} } catch {}
Start-Process -FilePath ${psSingleQuote(exeFile.path)} -WorkingDirectory ${psSingleQuote(exeFile.parent.path)}
''';
    await File(scriptPath).writeAsString(script);
    await Process.start('powershell.exe', [
      '-NoProfile',
      '-ExecutionPolicy',
      'Bypass',
      '-WindowStyle',
      'Hidden',
      '-File',
      scriptPath,
    ]);
    await Future<void>.delayed(const Duration(milliseconds: 500));
    exit(0);
  }
}
