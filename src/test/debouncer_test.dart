import 'package:fake_async/fake_async.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:yayma/src/features/core/services/debouncer.dart';

void main() {
  test('run fires once after the delay, not before', () {
    fakeAsync((async) {
      final debouncer = Debouncer();
      var calls = 0;
      debouncer.run(() => calls++, const Duration(milliseconds: 100));
      expect(debouncer.isPending, isTrue);

      async.elapse(const Duration(milliseconds: 99));
      expect(calls, 0);
      async.elapse(const Duration(milliseconds: 1));
      expect(calls, 1);
      expect(debouncer.isPending, isFalse);
      debouncer.dispose();
    });
  });

  test('run is a classic debounce: re-triggering restarts the countdown', () {
    fakeAsync((async) {
      final debouncer = Debouncer();
      var last = '';
      debouncer.run(() => last = 'first', const Duration(milliseconds: 100));
      async.elapse(const Duration(milliseconds: 50));
      debouncer.run(() => last = 'second', const Duration(milliseconds: 100));

      async.elapse(const Duration(milliseconds: 99));
      expect(last, '');
      async.elapse(const Duration(milliseconds: 1));
      expect(last, 'second');
      debouncer.dispose();
    });
  });

  test('runOnce does not restart the countdown or replace the action', () {
    fakeAsync((async) {
      final debouncer = Debouncer();
      var last = '';
      debouncer.runOnce(
        () => last = 'first',
        const Duration(milliseconds: 100),
      );
      async.elapse(const Duration(milliseconds: 50));
      debouncer.runOnce(
        () => last = 'second',
        const Duration(milliseconds: 100),
      );

      async.elapse(const Duration(milliseconds: 50));
      expect(last, 'first');
      async.elapse(const Duration(milliseconds: 100));
      expect(last, 'first');
      debouncer.dispose();
    });
  });

  test('cancel drops the pending action', () {
    fakeAsync((async) {
      final debouncer = Debouncer();
      var calls = 0;
      debouncer
        ..run(() => calls++, const Duration(milliseconds: 100))
        ..cancel();
      expect(debouncer.isPending, isFalse);

      async.elapse(const Duration(seconds: 1));
      expect(calls, 0);
      debouncer.dispose();
    });
  });

  test('dispose drops the pending action and is idempotent', () {
    fakeAsync((async) {
      final debouncer = Debouncer();
      var calls = 0;
      debouncer
        ..runOnce(() => calls++, const Duration(milliseconds: 100))
        ..dispose()
        ..dispose();
      expect(debouncer.isPending, isFalse);

      async.elapse(const Duration(seconds: 1));
      expect(calls, 0);
    });
  });

  test('a fired action can schedule a new one from its callback', () {
    fakeAsync((async) {
      final debouncer = Debouncer();
      var calls = 0;
      void action() {
        calls++;
        if (calls == 1) {
          debouncer.run(action, const Duration(milliseconds: 50));
        }
      }

      debouncer.run(action, const Duration(milliseconds: 50));
      async.elapse(const Duration(milliseconds: 50));
      expect(calls, 1);
      expect(debouncer.isPending, isTrue);

      async.elapse(const Duration(milliseconds: 50));
      expect(calls, 2);
      expect(debouncer.isPending, isFalse);
    });
  });
}
