import 'package:flutter_test/flutter_test.dart';
import 'package:yayma/src/features/settings/services/update_service.dart';

UpdateAsset asset(String name) => UpdateAsset(
  name: name,
  url: Uri.parse('https://example.invalid/$name'),
  size: 1,
);

void main() {
  group('releaseRepoTag', () {
    AppUpdateInfo info(String url, [String latest = 'v1.0.0']) => AppUpdateInfo(
      latestVersion: latest,
      changelog: '',
      url: url,
      hasUpdate: true,
    );

    test('parses repo and tag from a release page URL', () {
      final (repo, tag) = UpdateService.releaseRepoTag(
        info('https://github.com/DarkPlayOff/YAYMA/releases/tag/v2.0.0'),
      );
      expect(repo, 'DarkPlayOff/YAYMA');
      expect(tag, 'v2.0.0');
    });

    test('falls back to latestVersion without a tag segment', () {
      final (repo, tag) = UpdateService.releaseRepoTag(
        info('https://github.com/DarkPlayOff/YAYMA/releases/latest', 'v3.0.0'),
      );
      expect(repo, 'DarkPlayOff/YAYMA');
      expect(tag, 'v3.0.0');
    });

    test('rejects URLs with too few segments', () {
      expect(
        () => UpdateService.releaseRepoTag(info('https://github.com')),
        throwsA(isA<UpdateException>()),
      );
    });
  });

  group('asset name predicates', () {
    test('APK detection is case-insensitive', () {
      expect(UpdateService.isApkAssetName('yayma-arm64-v8a.apk'), isTrue);
      expect(UpdateService.isApkAssetName('yayma-arm64-v8a.APK'), isTrue);
      expect(UpdateService.isApkAssetName('yayma-setup.exe'), isFalse);
    });

    test('portable zip requires windows-x64 and .zip', () {
      expect(
        UpdateService.isWindowsPortableAssetName('yayma-windows-x64-2.0.0.zip'),
        isTrue,
      );
      expect(
        UpdateService.isWindowsPortableAssetName(
          'yayma-windows-setup-2.0.0.zip',
        ),
        isFalse,
      );
      expect(
        UpdateService.isWindowsPortableAssetName('yayma-windows-x64-2.0.0.exe'),
        isFalse,
      );
    });

    test('installer detection requires windows-setup and .exe', () {
      expect(
        UpdateService.isWindowsInstallerAssetName(
          'yayma-windows-setup-2.0.0.exe',
        ),
        isTrue,
      );
      expect(
        UpdateService.isWindowsInstallerAssetName(
          'yayma-windows-x64-2.0.0.exe',
        ),
        isFalse,
      );
    });
  });

  group('pickPreferredAsset', () {
    test('prefers an x64 asset over earlier-listed ones', () {
      final picked = UpdateService.pickPreferredAsset([
        asset('yayma-windows-setup-arm64.exe'),
        asset('yayma-windows-setup-x64.exe'),
      ]);
      expect(picked.name, 'yayma-windows-setup-x64.exe');
    });

    test('falls back to the first asset without x64', () {
      final picked = UpdateService.pickPreferredAsset([
        asset('yayma-windows-setup.exe'),
      ]);
      expect(picked.name, 'yayma-windows-setup.exe');
    });
  });

  group('psSingleQuote', () {
    test('wraps plain paths unchanged', () {
      expect(UpdateService.psSingleQuote(r'C:\Temp\a.zip'), r"'C:\Temp\a.zip'");
    });

    test('doubles embedded single quotes', () {
      expect(
        UpdateService.psSingleQuote(r"C:\Users\O'Brien\yayma.exe"),
        r"'C:\Users\O''Brien\yayma.exe'",
      );
    });
  });
}
