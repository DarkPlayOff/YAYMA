#extension GL_GOOGLE_include_directive : enable

precision highp float;

#include <flutter/runtime_effect.glsl>

// One noise sample per grid cell, accumulated over NUM_LAYERS depth layers.
// Output is additive light; the painter composites it with BlendMode.screen.
// Uniform indices are assigned manually in PixelPerfectVibePainter
// (lib/src/features/core/views/layout/background.dart) — keep both in sync.
uniform vec2 vScreenOffset; // 0-1: screenSize / min(w, h)
uniform float vUvScale;     // 2:   2 / min(w, h)
uniform float vNoiseTime;   // 3:   time * 0.3 (own clock, see painter)
uniform float vTriTime;     // 4:   time * 0.01, drives the wind sway
uniform float vGain;        // 5:   unused; keeps vColor at 6-23
uniform vec3 vColor[6];     // 6-23

out vec4 fragColor;

#define TAU 6.2831853

#define NUM_LAYERS 20
#define SPREAD 0.5
#define SNOW_SIZE 0.5
#define SPEED 0.5
// There is no alpha to mix, so this only lifts the snow's brightness.
#define SNOW_BRIGHTNESS 0.2
#define MAX_WIND 0.12

// The hash matrix, stored transposed: NOISE_ROWS[i] is its i-th row, so the
// product's i-th component is dot(row i, noiseVal). Rows .x and .y are all
// that is used.
const mat3 NOISE_ROWS = mat3(
  vec3(13.323122, 21.1212, 21.8112),
  vec3(23.5112, 28.7312, 14.7212),
  vec3(21.71123, 11.9312, 61.3934)
);

// Brightness of one depth layer. Higher layers fall slower and dimmer, which
// is what makes the parallax read as depth; the layer nearest `focus` is the
// sharpest.
float snowLayer(vec2 coord, float layer, float t, float focus, float wind) {
  float layerScale = 1.0 + layer * 0.5 / (SNOW_SIZE * 2.0);
  vec2 scaled = coord * layerScale;

  // Per-layer shear gives each depth its own drift; wind pushes sideways.
  vec2 movement = vec2(
    scaled.y * (SPREAD * mod(layer * 7.238917, 1.0) - SPREAD * 0.5) -
        wind * SPEED * t * 0.5,
    -SPEED * t / (1.0 + layer * 0.015)
  );
  vec2 finalCoord = scaled + movement;

  vec3 noiseInput = vec3(floor(finalCoord), 31.189 + layer);
  // fract() of the integral .xy components is always zero, so only the layer
  // term keeps its fraction.
  vec3 noiseVal = floor(noiseInput) * 0.00001 +
                  vec3(0.0, 0.0, fract(noiseInput.z));
  // Only the .x and .y streams are used. The division is guarded: fract() can
  // be zero for some cells, and the resulting inf/NaN paints garbage pixels.
  float randX = fract((31415.9 + noiseVal.x) /
                      max(fract(dot(NOISE_ROWS[0], noiseVal)), 0.0001));
  float randY = fract((31415.9 + noiseVal.y) /
                      max(fract(dot(NOISE_ROWS[1], noiseVal)), 0.0001));

  // Distance to the speck's two jittered axes inside the cell. Both components
  // are >= 0, so max(x - y, x + y) is just x + y; both must be small at once,
  // which leaves one soft speck per cell.
  vec2 shape = abs(mod(finalCoord, 1.0) - 0.5 +
                   0.9 * vec2(randX, randY) - 0.45);
  shape += 0.01 * abs(2.0 * fract(10.0 * finalCoord.yx) - 1.0);
  float shapeValue =
      0.6 * (shape.x + shape.y) + max(shape.x, shape.y) - 0.01;

  // Blurrier toward both ends of the depth range: that spreads the near layers
  // into the soft bokeh that sells the distance.
  float edgeSoftness = 0.005 + 0.05 * min(0.5 * abs(layer - focus), 1.0);

  return smoothstep(edgeSoftness, -edgeSoftness, shapeValue) *
         (randX / (1.0 + 0.01 * layer));
}

void main() {
  // Halving the centered coordinates makes one unit one screen height, which
  // is the scale the flake sizes are tuned for.
  vec2 uv = (FlutterFragCoord().xy * vUvScale - vScreenOffset) * 0.5;
  float wind = MAX_WIND * sin(vTriTime * TAU);
  // The focus plane drifts slowly, so the bokeh blooms and then tightens. It is
  // the same for every layer, so it is computed once.
  float focus = 5.0 + 5.0 * sin(vNoiseTime * 0.1);

  float accumulation = 0.0;
  for (int i = 0; i < NUM_LAYERS; i++) {
    accumulation += snowLayer(uv, float(i), vNoiseTime, focus, wind);
  }

  // length(vec3(a, a, a)) is sqrt(3) * a.
  float intensity = clamp(accumulation * 1.7320508, 0.0, 1.0);
  // Snow is white; the cover palette only tints it lightly.
  vec3 tint = mix(vec3(1.0),
                  mix(vColor[0], vColor[3], clamp(uv.y + 0.5, 0.0, 1.0)),
                  0.12);
  vec3 snowColor = tint * (1.0 + SNOW_BRIGHTNESS) * 0.9;

  fragColor = vec4(clamp(snowColor * intensity, 0.0, 1.0), 1.0);
}
