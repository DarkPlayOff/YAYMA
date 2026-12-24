import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:yayma/src/features/core/views/widgets/play_pause_button.dart';

Future<void> _mount(
  WidgetTester tester, {
  required bool isPlaying,
  required VoidCallback onPressed,
}) async {
  await tester.pumpWidget(
    MaterialApp(
      home: Scaffold(
        body: Center(
          child: PlayPauseButton(
            isPlaying: isPlaying,
            size: 48,
            color: Colors.orange,
            onPressed: onPressed,
          ),
        ),
      ),
    ),
  );
}

void main() {
  testWidgets('tap forwards to onPressed and the shape stays put', (
    tester,
  ) async {
    var presses = 0;
    await _mount(tester, isPlaying: false, onPressed: () => presses++);

    await tester.tap(find.byType(PlayPauseButton));
    await tester.pumpAndSettle();
    await tester.tap(find.byType(PlayPauseButton));
    await tester.pumpAndSettle();

    expect(presses, 2);
    expect(find.byIcon(Icons.play_arrow_rounded), findsOneWidget);
  });

  testWidgets('shows the pause glyph while playing', (tester) async {
    await _mount(tester, isPlaying: true, onPressed: () {});

    expect(find.byIcon(Icons.pause_rounded), findsOneWidget);
    expect(find.byIcon(Icons.play_arrow_rounded), findsNothing);
  });
}
