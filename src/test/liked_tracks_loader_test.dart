// Tests interleave ingest steps with assertions on the published batches,
// so the cascade rewrite this lint wants would reorder the expectations.
// ignore_for_file: cascade_invocations

import 'dart:async';

import 'package:fake_async/fake_async.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:yayma/src/features/library/providers/library_provider.dart';
import 'package:yayma/src/rust_models.dart';

SimpleTrackDto _track(String id) => SimpleTrackDto(
  id: id,
  title: 'Track $id',
  artists: const [],
  durationMs: 0,
  isLiked: true,
  isDisliked: false,
  isSpoofed: false,
);

Iterable<String> _ids(List<SimpleTrackDto> tracks) => tracks.map((t) => t.id);

void main() {
  group('isHugeBatch / flushDelayFor', () {
    test('below the threshold uses the short delay', () {
      expect(LikedTracksLoader.isHugeBatch(0), isFalse);
      expect(LikedTracksLoader.isHugeBatch(999), isFalse);
      expect(
        LikedTracksLoader.flushDelayFor(999),
        const Duration(milliseconds: 250),
      );
    });

    test('at the threshold is not huge (strictly greater)', () {
      expect(LikedTracksLoader.isHugeBatch(1000), isFalse);
      expect(
        LikedTracksLoader.flushDelayFor(1000),
        const Duration(milliseconds: 250),
      );
    });

    test('above the threshold uses the huge delay', () {
      expect(LikedTracksLoader.isHugeBatch(1001), isTrue);
      expect(
        LikedTracksLoader.flushDelayFor(1001),
        const Duration(milliseconds: 1000),
      );
    });
  });

  group('ingest', () {
    test('dedupes by id across batches and within a batch', () {
      fakeAsync((async) {
        final published = <List<SimpleTrackDto>>[];
        final loaded = <int>[];
        final loader = LikedTracksLoader(
          onPublish: published.add,
          onLoadedCount: loaded.add,
        );

        loader.ingest([_track('a'), _track('a'), _track('b')]);
        // The first chunk of a sequence publishes immediately.
        expect(_ids(published.single), ['a', 'b']);
        // ingest reports the count, then the immediate publish repeats it.
        expect(loaded, [2, 2]);

        loader.ingest([_track('b'), _track('c')]);
        // The count updates immediately; the publish is throttled.
        expect(loaded, [2, 2, 3]);
        expect(published, hasLength(1));

        async.elapse(const Duration(milliseconds: 250));
        expect(_ids(published.last), ['a', 'b', 'c']);
        expect(loaded, [2, 2, 3, 3]);

        unawaited(loader.dispose());
      });
    });

    test('flush publishes a copy detached from the accumulator', () {
      fakeAsync((async) {
        final published = <List<SimpleTrackDto>>[];
        final loader = LikedTracksLoader(onPublish: published.add);

        loader.ingest([_track('a')]);
        final first = published.single;

        loader.ingest([_track('b')]);
        async.elapse(const Duration(milliseconds: 250));

        expect(_ids(first), ['a']);
        expect(_ids(published.last), ['a', 'b']);
        expect(identical(first, published.last), isFalse);

        unawaited(loader.dispose());
      });
    });

    test('search mode suppresses the loaded count but still publishes', () {
      fakeAsync((async) {
        final published = <List<SimpleTrackDto>>[];
        final loaded = <int>[];
        final loader = LikedTracksLoader(
          onPublish: published.add,
          onLoadedCount: loaded.add,
          isSearch: true,
        );

        loader.ingest([_track('a')]);
        loader.ingest([_track('b')]);
        async.elapse(const Duration(milliseconds: 250));

        expect(loaded, isEmpty);
        expect(_ids(published.last), ['a', 'b']);

        unawaited(loader.dispose());
      });
    });

    test('huge accumulations wait for the long flush delay', () {
      fakeAsync((async) {
        final published = <List<SimpleTrackDto>>[];
        final loader = LikedTracksLoader(onPublish: published.add);

        loader.ingest([_track('0')]);
        loader.ingest([for (var i = 1; i <= 1001; i++) _track('$i')]);

        async.elapse(const Duration(milliseconds: 999));
        expect(published, hasLength(1));

        async.elapse(const Duration(milliseconds: 1));
        expect(published.last, hasLength(1002));

        unawaited(loader.dispose());
      });
    });

    test('flushNow publishes a pending batch without waiting', () {
      fakeAsync((async) {
        final published = <List<SimpleTrackDto>>[];
        final loader = LikedTracksLoader(onPublish: published.add);

        loader.ingest([_track('a')]);
        loader.ingest([_track('b')]);
        loader.flushNow();

        expect(published, hasLength(2));
        expect(_ids(published.last), ['a', 'b']);

        async.elapse(const Duration(seconds: 1));
        expect(published, hasLength(2));

        unawaited(loader.dispose());
      });
    });

    test('dispose cancels a pending flush, is idempotent, drops input', () {
      fakeAsync((async) {
        var publishes = 0;
        final loader = LikedTracksLoader(onPublish: (_) => publishes++);

        loader.ingest([_track('a')]);
        loader.ingest([_track('b')]);
        expect(publishes, 1);

        unawaited(loader.dispose());
        unawaited(loader.dispose());
        loader.ingest([_track('c')]);

        async.elapse(const Duration(seconds: 5));
        expect(publishes, 1);
        expect(loader.hasSubscription, isFalse);
      });
    });
  });
}
