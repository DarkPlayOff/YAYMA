//! The cover carousel of the Windows taskbar preview: the current cover
//! between the previous and the next one, moving like the covers of the
//! Flutter UI. The state machine and the rasteriser are pure, so they are
//! unit-tested without DWM; `thumbnail.rs` feeds tracks in and hands frames
//! to the window.
//!
//! Every length is relative so one sampled frame paints each bitmap size DWM
//! asks for: a sprite's `x`/`side` are in current-cover sides, a strip
//! position is in pitches (the distance between two neighbouring covers).

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use parking_lot::Mutex;

use super::thumbnail_motion::{
    Curve, EASE_OUT_BACK, EASE_OUT_CUBIC, LINEAR, Running, Spring, SpringMotion, Tolerance, Tween,
};

/// `AppCoverMotion.largePausedScale`: how far the big cover shrinks while the
/// track is paused.
pub const PAUSED_SCALE: f32 = 0.92;
/// `HomeCoverWidget`: the cover follows the play state through
/// `AnimatedScale(duration: 400 ms, curve: Curves.easeOutBack)`.
const PAUSE_DURATION: Duration = Duration::from_millis(400);
const PAUSE_CURVE: Curve = EASE_OUT_BACK;

/// `HomeCoverWidget`: a replaced cover goes through `AnimatedSwitcher(duration:
/// 500 ms)` with its default linear curve and the `0.9 -> 1` scale of its
/// transition builder.
const SWITCH_DURATION: Duration = Duration::from_millis(500);
const SWITCH_START_SCALE: f32 = 0.9;

/// `kCoverSwipeExpandSpring`: the slide of the full player's cover carousel.
const SWIPE_SPRING: Spring = Spring {
    mass: 1.0,
    stiffness: 420.0,
    damping: 38.0,
};
/// `kCoverSwipeSettleTolerance` (0.5 px, 24 px/s) for a cover of about 400 px,
/// in pitches.
const SWIPE_TOLERANCE: Tolerance = Tolerance {
    distance: 0.5 / 400.0,
    velocity: 24.0 / 400.0,
};
/// `kCoverCatchUpDuration` with `Curves.easeOutCubic`: the short slide that
/// carries a burst of skips on to the newest track.
const CATCH_UP_DURATION: Duration = Duration::from_millis(140);

/// Side of the current cover at rest, in frame heights.
const CENTRE_COVER: f32 = 1.0;
/// `kCoverSwipeGap` (24 px next to a 400 px cover): the distance between two
/// neighbouring covers, relative to the current cover's side.
const NEIGHBOUR_GAP: f32 = 0.06;
/// Side of a neighbouring cover relative to the current one.
const NEIGHBOUR_SCALE: f32 = 0.75;
/// Neighbouring covers are darkened to keep the current one in focus.
const NEIGHBOUR_DIM: f32 = 0.7;
/// Corner radius of a cover, relative to its side.
const CORNER_RADIUS: f32 = 0.12;

/// Distance between the centres of two neighbouring covers, in
/// current-cover sides: half the current one, the gap, half a neighbour.
const PITCH: f32 = 0.5 + 0.5 * NEIGHBOUR_SCALE + NEIGHBOUR_GAP;
/// Replaced strips still fading out; an older one is dropped before a pile-up.
const MAX_LEAVING: usize = 3;
/// Decoded covers kept around, so returning to a recent track needs no decode.
const COVER_CACHE_SIZE: usize = 8;
/// The tile shown for a cover that is still loading or that a track lacks:
/// translucent grey, premultiplied BGRA in 0..1.
const PLACEHOLDER: [f32; 4] = [0.25, 0.25, 0.25, 0.5];
/// A byte of pixel data as its share of full intensity. A multiply, not a
/// divide: the rasteriser does this several times per pixel.
const UNIT: f32 = 1.0 / 255.0;

/// One cover of the queue handed to the carousel.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Slot {
    pub track_id: String,
    /// Cache key of the artwork, `None` for a track without a cover.
    pub cover: Option<String>,
}

/// Side of the current cover at rest, in frame heights. It keeps its height,
/// shrinking only on a frame narrower than it is tall; the neighbours then run
/// off the left and right edges instead of shrinking the whole carousel.
pub fn centre_cover(width: u32, height: u32) -> f32 {
    let aspect = width as f32 / height as f32;
    CENTRE_COVER.min(aspect)
}

/// Direction of a track change, the way `CoverSwipeController` works it out
/// (`coverMoveDirection`): -1 backwards, +1 forwards, 0 when the queue cannot
/// tell. Both tracks are placed in the queue by id, which also covers a
/// replaced queue (the old track is unknown there) and a shuffle that moved
/// the current one. A two-track queue therefore reads as a plain step, like
/// the in-app UI: with repeat-all a wrap and a step are indistinguishable by
/// index alone, and matching the UI matters more than guessing either way.
pub fn change_direction(ids: &[impl AsRef<str>], from: Option<&str>, to: &str) -> i32 {
    let Some(from) = from else {
        return 0;
    };
    let (Some(old), Some(new)) = (position(ids, from), position(ids, to)) else {
        return 0;
    };
    move_direction(old, new, ids.len())
}

/// `coverMoveDirection`. Wraps at the ends are only inferred for queues longer
/// than two tracks, where they cannot be confused with an ordinary adjacent
/// move.
fn move_direction(old: usize, new: usize, count: usize) -> i32 {
    if old == new {
        return 0;
    }
    if count > 2 && old == count - 1 && new == 0 {
        return 1;
    }
    if count > 2 && old == 0 && new == count - 1 {
        return -1;
    }
    if new > old { 1 } else { -1 }
}

fn position(ids: &[impl AsRef<str>], id: &str) -> Option<usize> {
    ids.iter().position(|candidate| candidate.as_ref() == id)
}

/// A decoded cover in premultiplied BGRA plus the half-resolution chain below
/// it, so a cover can be drawn at any size without shimmering while it scales.
pub struct MipImage {
    levels: Vec<Level>,
}

struct Level {
    width: u32,
    height: u32,
    /// Bytes per row.
    row_bytes: usize,
    px: Vec<u8>,
}

impl MipImage {
    pub fn from_premultiplied_bgra(width: u32, height: u32, px: Vec<u8>) -> Option<Self> {
        let bytes = (width as usize)
            .checked_mul(height as usize)?
            .checked_mul(4)?;
        if width == 0 || height == 0 || px.len() != bytes {
            return None;
        }
        let mut levels = vec![Level::new(width, height, px)];
        while let Some(top) = levels
            .last()
            .filter(|level| level.width > 1 || level.height > 1)
        {
            let halved = top.halved();
            levels.push(halved);
        }
        Some(Self { levels })
    }
}

impl std::fmt::Debug for MipImage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MipImage")
            .field("width", &self.levels[0].width)
            .field("height", &self.levels[0].height)
            .finish()
    }
}

impl Level {
    fn new(width: u32, height: u32, px: Vec<u8>) -> Self {
        Self {
            width,
            height,
            row_bytes: width as usize * 4,
            px,
        }
    }

    /// Bytes to the next row; a single row has none and reads itself.
    fn below(&self) -> usize {
        if self.height > 1 { self.row_bytes } else { 0 }
    }

    /// Bytes to the next texel on the right; a single column reads itself.
    fn right(&self) -> usize {
        if self.width > 1 { 4 } else { 0 }
    }

    /// The next coarser mip: every texel is the average of the 2x2 block under
    /// it, clamped at the edges.
    fn halved(&self) -> Self {
        let (width, height) = (self.width.div_ceil(2), self.height.div_ceil(2));
        let mut px = vec![0u8; width as usize * height as usize * 4];
        for y in 0..height as usize {
            let top = (2 * y).min(self.height as usize - 1);
            let below = (top + 1).min(self.height as usize - 1);
            for x in 0..width as usize {
                let left = (2 * x).min(self.width as usize - 1);
                let right = (left + 1).min(self.width as usize - 1);
                let corners = [
                    top * self.row_bytes + left * 4,
                    top * self.row_bytes + right * 4,
                    below * self.row_bytes + left * 4,
                    below * self.row_bytes + right * 4,
                ];
                let out = y * width as usize * 4 + x * 4;
                for channel in 0..4 {
                    let sum: u16 = corners
                        .iter()
                        .map(|corner| self.px[corner + channel] as u16)
                        .sum();
                    px[out + channel] = ((sum + 2) / 4) as u8;
                }
            }
        }
        Self::new(width, height, px)
    }
}

/// Where a pixel centre falls between two texels of one axis.
#[derive(Clone, Copy)]
struct Tap {
    index: u32,
    frac: f32,
}

impl Tap {
    /// `frac` is the position along the axis, as a fraction of its length
    /// with pixel centres at 0.5.
    fn new(size: u32, frac: f32) -> Self {
        let pos = (frac * size as f32 - 0.5).clamp(0.0, size as f32 - 1.0);
        // The last texel has no right or bottom neighbour: read it as the
        // fully weighted one before it.
        let index = (pos as u32).min(size.saturating_sub(2));
        Self {
            index,
            frac: pos - index as f32,
        }
    }
}

#[derive(Clone, Copy)]
struct Cross {
    near: Tap,
    far: Tap,
}

impl Cross {
    /// For a cover drawn without artwork, where nothing is sampled.
    const BLANK: Self = Self {
        near: Tap {
            index: 0,
            frac: 0.0,
        },
        far: Tap {
            index: 0,
            frac: 0.0,
        },
    };
}

/// What is the same for a whole column of a cover.
#[derive(Clone, Copy)]
struct Column {
    cross: Cross,
    /// Distance from the vertical edges, positive inside the cover.
    from_edge: f32,
}

/// Reads a cover at the size it is drawn at: bilinear from the mip level
/// nearest to that size, blended into the next coarser one.
struct Sampler<'a> {
    near: &'a Level,
    far: &'a Level,
    blend: f32,
}

impl<'a> Sampler<'a> {
    fn new(image: &'a MipImage, side: f32) -> Self {
        let last = image.levels.len() - 1;
        let lod = (image.levels[0].width as f32 / side)
            .log2()
            .clamp(0.0, last as f32);
        let near = lod as usize;
        let far = (near + 1).min(last);
        Self {
            near: &image.levels[near],
            far: &image.levels[far],
            blend: lod - near as f32,
        }
    }

    fn column(&self, u: f32) -> Cross {
        Cross {
            near: Tap::new(self.near.width, u),
            far: Tap::new(self.far.width, u),
        }
    }

    fn row(&self, v: f32) -> Cross {
        Cross {
            near: Tap::new(self.near.height, v),
            far: Tap::new(self.far.height, v),
        }
    }

    /// Premultiplied BGRA in 0..1.
    fn pixel(&self, column: &Cross, row: &Cross) -> [f32; 4] {
        let near = bilinear(self.near, column.near, row.near);
        if self.blend <= 0.0 {
            return near;
        }
        let far = bilinear(self.far, column.far, row.far);
        std::array::from_fn(|channel| near[channel] + (far[channel] - near[channel]) * self.blend)
    }
}

fn bilinear(level: &Level, column: Tap, row: Tap) -> [f32; 4] {
    let (right, below) = (level.right(), level.below());
    let i = row.index as usize * level.row_bytes + column.index as usize * 4;
    let px = &level.px;
    // One packed read per tap instead of four checked byte loads.
    let tap = |offset: usize| -> u32 {
        px.get(i + offset..i + offset + 4).map_or(0, |bytes| {
            u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])
        })
    };
    let (top_left, top_right, bottom_left, bottom_right) =
        (tap(0), tap(right), tap(below), tap(below + right));
    let mut out = [0.0f32; 4];
    for (channel, out) in out.iter_mut().enumerate() {
        let shift = channel * 8;
        let (top_left, top_right) = (
            ((top_left >> shift) as u8) as f32,
            ((top_right >> shift) as u8) as f32,
        );
        let (bottom_left, bottom_right) = (
            ((bottom_left >> shift) as u8) as f32,
            ((bottom_right >> shift) as u8) as f32,
        );
        let top = top_left + (top_right - top_left) * column.frac;
        let bottom = bottom_left + (bottom_right - bottom_left) * column.frac;
        *out = (top + (bottom - top) * row.frac) * UNIT;
    }
    out
}

/// One cover of a frame. `x`/`y` is its centre in current-cover sides from the
/// frame centre, `side` its side in the same unit.
#[derive(Clone, Debug)]
pub struct Sprite {
    image: Option<Arc<MipImage>>,
    x: f32,
    y: f32,
    side: f32,
    alpha: f32,
    /// Brightness of the artwork: 1 for the current cover, neighbours are dimmed.
    dim: f32,
}

/// What a carousel shows at one instant, in drawing order.
#[derive(Clone, Debug, Default)]
pub struct Frame {
    sprites: Vec<Sprite>,
}

/// Draws `frame` into `out`, replacing what was there: top-down 32-bit
/// premultiplied BGRA, `width * height` pixels, transparent wherever no cover is.
pub fn paint(frame: &Frame, width: u32, height: u32, out: &mut [u8]) {
    out.fill(0);
    if width == 0 || height == 0 {
        return;
    }
    debug_assert_eq!(out.len(), width as usize * height as usize * 4);
    let unit = centre_cover(width, height) * height as f32;
    // One column buffer reused by every sprite of the frame.
    let mut columns = Vec::new();
    for sprite in &frame.sprites {
        draw(out, width, height, sprite, unit, &mut columns);
    }
}

fn draw(
    out: &mut [u8],
    width: u32,
    height: u32,
    sprite: &Sprite,
    unit: f32,
    columns: &mut Vec<Column>,
) {
    let side = sprite.side * unit;
    if side < 1.0 {
        return;
    }
    let half = side / 2.0;
    let (cx, cy) = (
        width as f32 / 2.0 + sprite.x * unit,
        height as f32 / 2.0 + sprite.y * unit,
    );
    let (left, top) = (cx - half, cy - half);
    // One pixel around the cover: the rounded edge is antialiased into it.
    let x0 = (left - 1.0).floor().clamp(0.0, width as f32) as u32;
    let x1 = (cx + half + 1.0).ceil().clamp(0.0, width as f32) as u32;
    let y0 = (top - 1.0).floor().clamp(0.0, height as f32) as u32;
    let y1 = (cy + half + 1.0).ceil().clamp(0.0, height as f32) as u32;

    let sampler = sprite.image.as_ref().map(|image| Sampler::new(image, side));
    // Every row samples the same columns and every column sits at the same
    // distance from the vertical edges, so solve both once per column.
    columns.clear();
    columns.extend((x0..x1).map(|x| Column {
        cross: sampler.as_ref().map_or(Cross::BLANK, |sampler| {
            sampler.column((x as f32 + 0.5 - left) / side)
        }),
        from_edge: half - (x as f32 + 0.5 - cx).abs(),
    }));

    let radius = side * CORNER_RADIUS;
    let stride = width as usize * 4;
    for y in y0..y1 {
        let from_edge_y = half - (y as f32 + 0.5 - cy).abs();
        let row = sampler
            .as_ref()
            .map(|sampler| sampler.row((y as f32 + 0.5 - top) / side));
        for (x, column) in (x0..x1).zip(columns.iter()) {
            let coverage = coverage(column.from_edge, from_edge_y, radius);
            if coverage <= 0.0 {
                continue;
            }
            let color = match (row.as_ref(), sampler.as_ref()) {
                (Some(row), Some(sampler)) => sampler.pixel(&column.cross, row),
                // Still loading, or a track without a cover.
                _ => PLACEHOLDER,
            };
            let visibility = coverage * sprite.alpha;
            if color[3] * visibility <= 0.0 {
                continue;
            }
            let (b, g, r, a) = (color[0], color[1], color[2], color[3]);
            blend(
                &mut out[y as usize * stride + x as usize * 4..],
                [
                    b * visibility * sprite.dim,
                    g * visibility * sprite.dim,
                    r * visibility * sprite.dim,
                    a * visibility,
                ],
            );
        }
    }
}

/// Coverage (0..=1) of a pixel of a rounded square, given its distance to the
/// vertical (`x`) and horizontal (`y`) straight edges, positive inside. Along
/// an edge the nearer one decides, with a 1 px antialiased band; only the
/// corner squares need the arc.
fn coverage(x: f32, y: f32, radius: f32) -> f32 {
    if x >= radius || y >= radius {
        return (x.min(y) + 0.5).clamp(0.0, 1.0);
    }
    let (cx, cy) = (radius - x, radius - y);
    (radius + 0.5 - (cx * cx + cy * cy).sqrt()).clamp(0.0, 1.0)
}

/// Premultiplied "over": `color` is BGRA in 0..1, its RGB already weighted by its own alpha.
#[inline]
fn blend(dst: &mut [u8], color: [f32; 4]) {
    let keep = 1.0 - color[3];
    for i in 0..4 {
        let value = color[i] + dst[i] as f32 * UNIT * keep;
        dst[i] = (value * 255.0 + 0.5).clamp(0.0, 255.0) as u8;
    }
}

/// One cover placed on the strip.
#[derive(Clone, Debug)]
struct Placed {
    track_id: String,
    cover: Option<String>,
    /// Resting place in pitches from the centre: 0 is the current cover, -1
    /// the previous one, +1 the next.
    pos: f32,
}

impl Placed {
    fn new(slot: Slot, pos: f32) -> Self {
        Self {
            track_id: slot.track_id,
            cover: slot.cover,
            pos,
        }
    }
}

/// The carousel itself: every cover that is on screen or on its way out.
#[derive(Debug)]
struct Strip {
    placed: Vec<Placed>,
    /// Shift of the whole strip in pitches; non-zero only while a slide runs.
    offset: f32,
    slide: Option<Running>,
    /// Fade and scale-in while the strip replaces another one.
    enter: Option<Running>,
}

impl Strip {
    fn new(prev: Option<Slot>, cur: Slot, next: Option<Slot>, enter: Option<Running>) -> Self {
        let placed = [(prev, -1.0), (Some(cur), 0.0), (next, 1.0)]
            .into_iter()
            .filter_map(|(slot, pos)| slot.map(|slot| Placed::new(slot, pos)))
            .collect();
        Self {
            placed,
            offset: 0.0,
            slide: None,
            enter,
        }
    }

    fn shows(&self, track_id: &str) -> bool {
        self.placed
            .iter()
            .any(|placed| placed.pos == 0.0 && placed.track_id == track_id)
    }

    /// Where the strip is right now: its resting shift, or wherever a running
    /// slide has brought it.
    fn shown_offset(&self, now: Instant) -> f32 {
        self.slide
            .as_ref()
            .map_or(self.offset, |slide| slide.value(now))
    }

    /// Makes the strip hold exactly `slots` at rest. A cover already on it
    /// stays on screen and only takes its slot; a new one appears at its slot.
    /// A cover that belongs to no slot goes at once, unless it sits outside
    /// the three slots because a slide is still carrying it out.
    fn place(&mut self, slots: [(Option<&Slot>, f32); 3]) {
        let mut claimed = vec![false; self.placed.len()];
        for (slot, pos) in slots {
            let Some(slot) = slot else {
                continue;
            };
            let found = self
                .placed
                .iter_mut()
                .zip(&mut claimed)
                .find(|(placed, claimed)| !**claimed && placed.track_id == slot.track_id);
            match found {
                Some((placed, claimed)) => {
                    placed.pos = pos;
                    placed.cover = slot.cover.clone();
                    *claimed = true;
                }
                None => {
                    self.placed.push(Placed::new(slot.clone(), pos));
                    claimed.push(true);
                }
            }
        }
        let mut kept = Vec::with_capacity(self.placed.len());
        for (placed, claimed) in self.placed.drain(..).zip(claimed) {
            let off = placed.pos.abs();
            if claimed || (off > 1.0 && off <= 2.0) {
                kept.push(placed);
            }
        }
        self.placed = kept;
    }
}

/// A strip a non-adjacent change replaced, frozen where it was and still fading out.
#[derive(Debug)]
struct Leaving {
    placed: Vec<Placed>,
    offset: f32,
    /// Scale the strip was drawn at when it was frozen.
    scale: f32,
    fade: Running,
}

#[derive(Debug)]
struct CachedCover {
    key: String,
    image: Arc<MipImage>,
    used: u64,
}

/// State of the taskbar carousel: which covers are on the strip, what moves
/// and which artwork is decoded. Nothing here touches DWM; the caller samples
/// [`Frame`]s and decides when to show them.
#[derive(Debug)]
pub struct Carousel {
    strip: Option<Strip>,
    leaving: Vec<Leaving>,
    /// Play state the covers follow, already smoothed by the caller.
    playing: bool,
    pause: Option<Running>,
    images: Vec<CachedCover>,
    pending: Vec<(String, Vec<u8>)>,
    /// When each undecodable cover last failed to decode. Remembered (the
    /// caller applies a retry cooldown) so the feeder does not re-download
    /// and re-decode it on every signal change; entries never expire from
    /// the map, but stop blocking retries once the cooldown passes.
    failed: HashMap<String, Instant>,
    /// Bumped by every change a shown frame has to follow.
    revision: u64,
    clock: u64,
}

impl Default for Carousel {
    fn default() -> Self {
        Self::new()
    }
}

impl Carousel {
    pub fn new() -> Self {
        Self {
            strip: None,
            leaving: Vec::new(),
            playing: false,
            pause: None,
            images: Vec::new(),
            pending: Vec::new(),
            failed: HashMap::new(),
            revision: 0,
            clock: 0,
        }
    }

    /// Shows `prev`, `cur` and `next`, the queue's neighbours of `cur`. A
    /// change of the current track towards a neighbour (`direction`, +1
    /// forwards or -1 backwards) slides the carousel; any other change
    /// cross-fades. With no `cur` nothing plays and the covers fade out.
    pub fn set_tracks(
        &mut self,
        prev: Option<Slot>,
        cur: Option<Slot>,
        next: Option<Slot>,
        direction: i32,
        now: Instant,
    ) {
        self.revision += 1;

        let Some(cur) = cur else {
            if let Some(strip) = self.strip.take() {
                self.fade_out(strip, now);
            }
            return;
        };

        if let Some(strip) = self.strip.as_mut()
            && strip.shows(&cur.track_id)
        {
            // Still the same track: only its neighbours or its late artwork changed.
            strip.place([
                (prev.as_ref(), -1.0),
                (Some(&cur), 0.0),
                (next.as_ref(), 1.0),
            ]);
            return;
        }

        // A slide only works when the new current cover is already on the
        // strip as the neighbour it moves in from: a jump of more than one
        // track must cross-fade instead, or the new previous cover pops into
        // the centre while the old one vanishes.
        if direction != 0
            && let Some(strip) = self.strip.as_ref()
            && strip
                .placed
                .iter()
                .any(|placed| placed.track_id == cur.track_id && placed.pos == direction as f32)
            && let Some(mut strip) = self.strip.take()
        {
            // Carousel slide. Every cover steps one pitch away from the
            // incoming one, and the strip is shifted by that pitch first, so
            // the picture has not moved yet when the slide starts.
            let shown = strip.shown_offset(now);
            // A slide that already settled still sits in `slide` until a frame
            // is painted after it ended, which may never happen: a change right
            // after a finished one must start the swipe spring, not the
            // 140 ms catch-up, or that slide visibly speeds up.
            let sliding = strip
                .slide
                .as_ref()
                .is_some_and(|slide| !slide.is_done(now));
            strip.offset = shown + direction as f32;
            for placed in &mut strip.placed {
                placed.pos -= direction as f32;
            }
            strip.place([
                (prev.as_ref(), -1.0),
                (Some(&cur), 0.0),
                (next.as_ref(), 1.0),
            ]);
            strip.slide = Some(if sliding {
                // Another skip landed mid-slide: catch up from where the strip
                // is, as the full player does.
                Running::tween(
                    Tween::new(strip.offset, 0.0, CATCH_UP_DURATION, EASE_OUT_CUBIC),
                    now,
                )
            } else {
                Running::spring(
                    SpringMotion::new(SWIPE_SPRING, strip.offset, 0.0, SWIPE_TOLERANCE),
                    now,
                )
            });
            self.strip = Some(strip);
            return;
        }

        // Not a neighbouring track: cross-fade, like the home cover's AnimatedSwitcher.
        let replaced = if let Some(strip) = self.strip.take() {
            self.fade_out(strip, now);
            true
        } else {
            self.leaving.iter().any(|layer| !layer.fade.is_done(now))
        };
        // Like AnimatedSwitcher, the very first cover appears without a transition.
        let enter =
            replaced.then(|| Running::tween(Tween::new(0.0, 1.0, SWITCH_DURATION, LINEAR), now));
        self.strip = Some(Strip::new(prev, cur, next, enter));
    }

    /// Keeps a replaced strip on screen while it fades out. An interrupted
    /// fade-in is run in reverse from where it stopped, as AnimatedSwitcher does.
    fn fade_out(&mut self, strip: Strip, now: Instant) {
        let shown = strip.enter.as_ref().map_or(1.0, |enter| enter.value(now));
        let offset = strip.shown_offset(now);
        let fade = Tween::new(shown, 0.0, SWITCH_DURATION.mul_f32(shown), LINEAR);
        self.leaving.push(Leaving {
            placed: strip.placed,
            offset,
            scale: SWITCH_START_SCALE + (1.0 - SWITCH_START_SCALE) * shown,
            fade: Running::tween(fade, now),
        });
        if self.leaving.len() > MAX_LEAVING {
            self.leaving.remove(0);
        }
    }

    /// Feeds the play state the covers follow: the current one shrinks while
    /// the track is paused and grows back when it plays.
    pub fn set_playing(&mut self, playing: bool, now: Instant) {
        self.revision += 1;
        // Where the cover is now, before the target moves: an interrupted
        // animation continues from there.
        let from = self.pause_scale(now);
        self.playing = playing;
        let to = if playing { 1.0 } else { PAUSED_SCALE };
        self.pause = (from != to)
            .then(|| Running::tween(Tween::new(from, to, PAUSE_DURATION, PAUSE_CURVE), now));
    }

    /// Scale of the current cover at `now`.
    fn pause_scale(&self, now: Instant) -> f32 {
        self.pause
            .as_ref()
            .map_or(if self.playing { 1.0 } else { PAUSED_SCALE }, |pause| {
                pause.value(now)
            })
    }

    /// Revision of the state a frame has to match; compare it with the one
    /// last painted to know whether a new frame is due.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Whether anything still moves at `now`.
    pub fn is_animating(&self, now: Instant) -> bool {
        let running = |motion: &Option<Running>| motion.as_ref().is_some_and(|m| !m.is_done(now));
        running(&self.pause)
            || self.leaving.iter().any(|layer| !layer.fade.is_done(now))
            || self
                .strip
                .as_ref()
                .is_some_and(|strip| running(&strip.slide) || running(&strip.enter))
    }

    /// Forgets what finished animating and can no longer change a frame.
    pub fn tidy(&mut self, now: Instant) {
        self.leaving.retain(|layer| !layer.fade.is_done(now));
        if let Some(strip) = self.strip.as_mut() {
            if strip.slide.as_ref().is_some_and(|slide| slide.is_done(now)) {
                strip.slide = None;
                strip.offset = 0.0;
                strip.placed.retain(|placed| placed.pos.abs() <= 1.0);
            }
            if strip.enter.as_ref().is_some_and(|enter| enter.is_done(now)) {
                strip.enter = None;
            }
        }
        if self.pause.as_ref().is_some_and(|pause| pause.is_done(now)) {
            self.pause = None;
        }
        self.evict_covers();
    }

    /// What the carousel shows at `now`.
    pub fn sample(&self, now: Instant) -> Frame {
        let pause = self.pause_scale(now);
        let mut sprites = Vec::new();
        for layer in &self.leaving {
            let alpha = layer.fade.value(now);
            for placed in &layer.placed {
                sprites.push(self.sprite(
                    placed,
                    placed.pos + layer.offset,
                    alpha,
                    layer.scale,
                    pause,
                ));
            }
        }
        if let Some(strip) = &self.strip {
            let (alpha, scale) = strip.enter.as_ref().map_or((1.0, 1.0), |enter| {
                let shown = enter.value(now);
                (
                    shown,
                    SWITCH_START_SCALE + (1.0 - SWITCH_START_SCALE) * shown,
                )
            });
            let offset = strip.shown_offset(now);
            for placed in &strip.placed {
                sprites.push(self.sprite(placed, placed.pos + offset, alpha, scale, pause));
            }
        }
        sprites.retain(|sprite| sprite.alpha > 0.001);
        Frame { sprites }
    }

    /// One cover at `at` pitches from the centre. Covers grow towards the
    /// centre, where the play state scales them; neighbours are dimmed.
    fn sprite(&self, placed: &Placed, at: f32, alpha: f32, scale: f32, pause: f32) -> Sprite {
        let aside = at.abs().min(1.0);
        Sprite {
            image: placed.cover.as_ref().and_then(|key| self.cover(key)),
            x: at * PITCH * scale,
            y: 0.0,
            side: (1.0 - (1.0 - NEIGHBOUR_SCALE) * aside)
                * (1.0 + (pause - 1.0) * (1.0 - aside))
                * scale,
            alpha,
            dim: 1.0 - (1.0 - NEIGHBOUR_DIM) * aside,
        }
    }

    pub fn has_cover(&self, key: &str) -> bool {
        self.cover(key).is_some()
    }

    fn cover(&self, key: &str) -> Option<Arc<MipImage>> {
        self.images
            .iter()
            .find(|cached| cached.key == key)
            .map(|cached| Arc::clone(&cached.image))
    }

    /// Hands over artwork bytes to decode. The decode itself is left to
    /// [`Self::decode_pending`], so it can run off the caller's thread.
    pub fn queue_cover(&mut self, key: &str, bytes: Vec<u8>) {
        if self.pending.iter().all(|(queued, _)| queued != key) {
            self.pending.push((key.to_owned(), bytes));
        }
    }

    pub fn take_pending_covers(&mut self) -> Vec<(String, Vec<u8>)> {
        std::mem::take(&mut self.pending)
    }

    /// Decodes everything [`Self::queue_cover`] queued. The carousel is locked
    /// only to take the queue and to put the results back, never while
    /// `decode` runs: a decode takes tens of milliseconds, and meanwhile the
    /// window asks for the carousel. What cannot be decoded is remembered in
    /// `failed`, so it is not queued again.
    pub fn decode_pending(
        carousel: &Mutex<Self>,
        now: Instant,
        mut decode: impl FnMut(&str, &[u8]) -> Option<MipImage>,
    ) {
        let pending = carousel.lock().take_pending_covers();
        let mut decoded = Vec::new();
        let mut failed = Vec::new();
        for (key, bytes) in pending {
            match decode(&key, &bytes) {
                Some(image) => decoded.push((key, Arc::new(image))),
                None => failed.push(key),
            }
        }
        let mut carousel = carousel.lock();
        for key in failed {
            carousel.failed.insert(key, now);
        }
        for (key, image) in decoded {
            carousel.install_cover(&key, image);
        }
    }

    /// Whether this cover's bytes could not be decoded recently enough that
    /// downloading it again is not worth it yet. A failure older than
    /// `cooldown` may be retried: the first failure may have been a corrupt
    /// partial download rather than a permanently bad image.
    pub fn cover_failed(&self, key: &str, now: Instant, cooldown: Duration) -> bool {
        self.failed_at(key)
            .is_some_and(|failed_at| now.saturating_duration_since(failed_at) < cooldown)
    }

    /// When this cover last failed to decode, if it ever did.
    pub fn failed_at(&self, key: &str) -> Option<Instant> {
        self.failed.get(key).copied()
    }

    /// Drops everything on screen at once (logout): no fade, no leftover
    /// track from the previous session for the next one to cross-fade from.
    /// Decoded covers stay cached by key; they are only reachable through a
    /// slot that names them.
    pub fn clear(&mut self) {
        self.revision += 1;
        self.strip = None;
        self.leaving.clear();
        self.playing = false;
        self.pause = None;
    }

    pub fn install_cover(&mut self, key: &str, image: Arc<MipImage>) {
        self.revision += 1;
        self.failed.remove(key);
        let cached = CachedCover {
            key: key.to_owned(),
            image,
            used: self.clock,
        };
        if let Some(existing) = self.images.iter_mut().find(|c| c.key == key) {
            *existing = cached;
        } else {
            self.images.push(cached);
        }
    }

    /// Forgets decoded covers that nothing on screen uses, least recently
    /// shown first.
    fn evict_covers(&mut self) {
        self.clock += 1;
        let on_screen = |key: &str| {
            self.strip
                .iter()
                .flat_map(|strip| &strip.placed)
                .chain(self.leaving.iter().flat_map(|layer| &layer.placed))
                .any(|placed| placed.cover.as_deref() == Some(key))
        };
        for cached in &mut self.images {
            if on_screen(&cached.key) {
                cached.used = self.clock;
            }
        }
        while self.images.len() > COVER_CACHE_SIZE {
            let oldest = self
                .images
                .iter()
                .enumerate()
                .filter(|(_, cached)| cached.used != self.clock)
                .min_by_key(|(_, cached)| cached.used)
                .map(|(index, _)| index);
            let Some(oldest) = oldest else {
                break;
            };
            self.images.remove(oldest);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-3
    }

    fn slot(id: &str) -> Slot {
        Slot {
            track_id: id.into(),
            cover: Some(format!("{id}://cover")),
        }
    }

    fn artwork() -> Arc<MipImage> {
        let px = (0..16).flat_map(|_| [0u8, 0, 255, 255]).collect();
        Arc::new(MipImage::from_premultiplied_bgra(4, 4, px).expect("a 4x4 cover"))
    }

    /// A carousel with a decoded cover for every track, so a sprite can be
    /// told apart by what it shows.
    struct Fixture {
        scene: Carousel,
        start: Instant,
        covers: Vec<(Arc<MipImage>, &'static str)>,
    }

    /// What is on screen: track, position in pitches, side, alpha.
    type Shown = Vec<(&'static str, f32, f32, f32)>;

    impl Fixture {
        fn new(tracks: &[&'static str]) -> Self {
            let mut fixture = Self {
                scene: Carousel::new(),
                start: Instant::now(),
                covers: Vec::new(),
            };
            for track in tracks {
                fixture.decode(track);
            }
            // The track plays unless a test says otherwise; the switch to it
            // lies in the past, so nothing is animating.
            fixture
                .scene
                .set_playing(true, fixture.start - Duration::from_secs(1));
            fixture
        }

        fn decode(&mut self, track: &'static str) {
            let image = artwork();
            self.covers.push((Arc::clone(&image), track));
            self.scene
                .install_cover(&slot(track).cover.expect("a cover key"), image);
        }

        fn at(&self, ms: u64) -> Instant {
            self.start + Duration::from_millis(ms)
        }

        /// What is on screen at `at`, after what finished animating was
        /// dropped, as the render thread does before every frame.
        fn shown(&mut self, at: Instant) -> Shown {
            self.scene.tidy(at);
            self.scene
                .sample(at)
                .sprites
                .iter()
                .map(|sprite| {
                    let track = sprite
                        .image
                        .as_ref()
                        .and_then(|image| {
                            self.covers
                                .iter()
                                .find(|(decoded, _)| Arc::ptr_eq(decoded, image))
                                .map(|(_, track)| *track)
                        })
                        .unwrap_or("?");
                    (track, sprite.x / PITCH, sprite.side, sprite.alpha)
                })
                .collect()
        }

        fn rests(&mut self, prev: &'static str, cur: &'static str, next: &'static str) {
            self.scene.set_tracks(
                Some(slot(prev)),
                Some(slot(cur)),
                Some(slot(next)),
                0,
                self.at(0),
            );
        }
    }

    fn track(shown: &Shown, track: &str) -> (f32, f32, f32) {
        shown
            .iter()
            .find(|(shown, ..)| *shown == track)
            .map(|(_, position, side, alpha)| (*position, *side, *alpha))
            .unwrap_or_else(|| panic!("{track} is not on screen"))
    }

    #[test]
    fn a_change_is_read_from_the_queue() {
        let ids = ["a", "b", "c", "d"];
        assert_eq!(change_direction(&ids, Some("a"), "b"), 1);
        assert_eq!(change_direction(&ids, Some("d"), "c"), -1);
        assert_eq!(change_direction(&ids, Some("b"), "a"), -1);
        // A skip over several tracks is still one forward move.
        assert_eq!(change_direction(&ids, Some("b"), "d"), 1);
        // First to last and back read as wrapping around the queue.
        assert_eq!(change_direction(&ids, Some("d"), "a"), 1);
        assert_eq!(change_direction(&ids, Some("a"), "d"), -1);
    }

    #[test]
    fn a_two_track_queue_reads_as_a_plain_step_like_the_ui() {
        // `coverMoveDirection` in Dart: the index delta decides, so a
        // repeat-all wrap in a two-track queue animates like a backward
        // step on screen. The preview matches the app instead of guessing
        // the wrap.
        let ids = ["a", "b"];
        assert_eq!(change_direction(&ids, Some("a"), "b"), 1);
        assert_eq!(change_direction(&ids, Some("b"), "a"), -1);
    }

    #[test]
    fn a_queue_that_cannot_tell_cross_fades() {
        let ids = ["a", "b", "c"];
        assert_eq!(change_direction(&ids, None, "b"), 0);
        // The old track is not in the queue any more: the queue was replaced.
        assert_eq!(change_direction(&ids, Some("zz"), "b"), 0);
        assert_eq!(change_direction(&ids, Some("b"), "zz"), 0);
        assert_eq!(change_direction(&ids, Some("b"), "b"), 0);
    }

    #[test]
    fn the_first_covers_appear_at_rest_on_both_sides() {
        let mut fixture = Fixture::new(&["p", "a", "n"]);
        fixture.rests("p", "a", "n");
        let shown = fixture.shown(fixture.at(0));

        let (position, side, alpha) = track(&shown, "a");
        assert!(close(position, 0.0) && close(side, 1.0) && close(alpha, 1.0));
        let (position, side, alpha) = track(&shown, "p");
        assert!(close(position, -1.0) && close(side, NEIGHBOUR_SCALE) && close(alpha, 1.0));
        let (position, side, alpha) = track(&shown, "n");
        assert!(close(position, 1.0) && close(side, NEIGHBOUR_SCALE) && close(alpha, 1.0));
        assert!(!fixture.scene.is_animating(fixture.at(0)));
    }

    #[test]
    fn an_empty_side_stays_empty() {
        let mut fixture = Fixture::new(&["a", "n"]);
        fixture
            .scene
            .set_tracks(None, Some(slot("a")), Some(slot("n")), 0, fixture.at(0));
        let shown = fixture.shown(fixture.at(0));
        assert_eq!(shown.len(), 2);
        assert!(shown.iter().all(|(track, ..)| *track != "p"));
    }

    #[test]
    fn advancing_slides_the_next_cover_to_the_centre() {
        let mut fixture = Fixture::new(&["p", "a", "n", "n2"]);
        fixture.rests("p", "a", "n");
        fixture.scene.set_tracks(
            Some(slot("a")),
            Some(slot("n")),
            Some(slot("n2")),
            1,
            fixture.at(1000),
        );

        // The slide starts on the old picture: the strip was shifted by a pitch.
        let start = fixture.shown(fixture.at(1000));
        assert!(close(track(&start, "p").0, -1.0));
        assert!(close(track(&start, "a").0, 0.0));
        assert!(close(track(&start, "n").0, 1.0));
        assert!(fixture.scene.is_animating(fixture.at(1000)));

        // Halfway the next cover is on its way in, growing as it approaches.
        let middle = fixture.shown(fixture.at(1100));
        assert!(track(&middle, "a").0 < -0.3 && track(&middle, "a").0 > -1.0);
        let (position, side, ..) = track(&middle, "n");
        assert!(position > 0.0 && position < 0.7);
        assert!(side > NEIGHBOUR_SCALE && side < 1.0);

        // It rests in the centre and the old previous cover has left.
        let end = fixture.shown(fixture.at(2000));
        let (position, side, alpha) = track(&end, "n");
        assert!(close(position, 0.0) && close(side, 1.0) && close(alpha, 1.0));
        assert!(close(track(&end, "a").0, -1.0) && close(track(&end, "a").1, NEIGHBOUR_SCALE));
        assert!(close(track(&end, "n2").0, 1.0));
        assert!(end.iter().all(|(track, ..)| *track != "p"));
        assert!(!fixture.scene.is_animating(fixture.at(2000)));
    }

    #[test]
    fn going_back_slides_the_previous_cover_to_the_centre() {
        let mut fixture = Fixture::new(&["p2", "p", "a", "n"]);
        fixture.rests("p", "a", "n");
        fixture.scene.set_tracks(
            Some(slot("p2")),
            Some(slot("p")),
            Some(slot("a")),
            -1,
            fixture.at(1000),
        );

        let middle = fixture.shown(fixture.at(1100));
        let (position, side, ..) = track(&middle, "p");
        assert!(position < 0.0 && position > -0.7);
        assert!(side > NEIGHBOUR_SCALE && side < 1.0);
        assert!(track(&middle, "a").0 > 0.3 && track(&middle, "a").0 < 1.0);

        let end = fixture.shown(fixture.at(2000));
        let (position, side, ..) = track(&end, "p");
        assert!(close(position, 0.0) && close(side, 1.0));
        assert!(close(track(&end, "p2").0, -1.0));
        assert!(close(track(&end, "a").0, 1.0));
        assert!(end.iter().all(|(track, ..)| *track != "n"));
    }

    #[test]
    fn a_skip_landing_mid_slide_continues_from_where_the_strip_is() {
        let mut fixture = Fixture::new(&["p", "a", "n", "n2", "n3"]);
        fixture.rests("p", "a", "n");
        // First skip, halfway through its slide when the second lands.
        fixture.scene.set_tracks(
            Some(slot("a")),
            Some(slot("n")),
            Some(slot("n2")),
            1,
            fixture.at(1000),
        );
        let before = fixture.shown(fixture.at(1100));
        fixture.scene.set_tracks(
            Some(slot("n")),
            Some(slot("n2")),
            Some(slot("n3")),
            1,
            fixture.at(1100),
        );
        let after = fixture.shown(fixture.at(1100));

        // Nothing still on screen jumped when the second skip landed.
        for name in ["a", "n", "n2"] {
            let (position, side, ..) = track(&before, name);
            let (now, now_side, ..) = track(&after, name);
            assert!(
                close(position, now) && close(side, now_side),
                "{name} jumped"
            );
        }
        // The burst still ends on the newest track.
        let end = fixture.shown(fixture.at(2000));
        let (position, ..) = track(&end, "n2");
        assert!(close(position, 0.0));
        assert!(close(track(&end, "n3").0, 1.0));
    }

    #[test]
    fn a_settled_slide_that_no_frame_tidied_still_starts_the_swipe_spring() {
        let mut fixture = Fixture::new(&["p", "a", "n", "n2", "n3"]);
        fixture.rests("p", "a", "n");
        fixture.scene.set_tracks(
            Some(slot("a")),
            Some(slot("n")),
            Some(slot("n2")),
            1,
            fixture.at(1000),
        );
        // The slide is over, but no frame was painted since: the render loop
        // skips the paint where nothing is animating any more, so `tidy` never
        // cleared the finished slide. The next change must not read it as a
        // slide still in flight.
        assert!(!fixture.scene.is_animating(fixture.at(2000)));
        fixture.scene.set_tracks(
            Some(slot("n")),
            Some(slot("n2")),
            Some(slot("n3")),
            1,
            fixture.at(2000),
        );

        // 100 ms in the swipe spring is still most of a pitch away; the
        // 140 ms catch-up would already be nearly home.
        let middle = fixture.shown(fixture.at(2100));
        let (position, ..) = track(&middle, "n2");
        assert!(position > 0.3 && position < 0.5, "rushed: {position}");

        let end = fixture.shown(fixture.at(2600));
        assert!(close(track(&end, "n2").0, 0.0));
    }

    #[test]
    fn a_jump_of_more_tracks_cross_fades_instead_of_sliding() {
        let mut fixture = Fixture::new(&["p", "a", "n", "c", "d", "e"]);
        fixture.rests("p", "a", "n");
        // `d` is two ahead of `a`, not the neighbour on screen, so even with
        // a forward direction there is no slide to start from.
        fixture.scene.set_tracks(
            Some(slot("c")),
            Some(slot("d")),
            Some(slot("e")),
            1,
            fixture.at(1000),
        );

        let start = fixture.shown(fixture.at(1000));
        assert!(close(track(&start, "a").0, 0.0) && close(track(&start, "a").2, 1.0));
        assert!(start.iter().all(|(track, ..)| *track != "d"));

        let middle = fixture.shown(fixture.at(1250));
        assert!(close(track(&middle, "a").2, 0.5));
        assert!(close(track(&middle, "d").2, 0.5));

        let end = fixture.shown(fixture.at(1600));
        assert!(close(track(&end, "d").0, 0.0));
        assert!(end.iter().all(|(track, ..)| *track != "a"));
    }

    #[test]
    fn a_jump_cross_fades_like_an_animated_switcher() {
        let mut fixture = Fixture::new(&["p", "a", "n", "x", "y", "z"]);
        fixture.rests("p", "a", "n");
        fixture.scene.set_tracks(
            Some(slot("x")),
            Some(slot("y")),
            Some(slot("z")),
            0,
            fixture.at(1000),
        );

        // It begins on the old picture.
        let start = fixture.shown(fixture.at(1000));
        assert!(close(track(&start, "a").2, 1.0));
        assert!(start.iter().all(|(track, ..)| *track != "y"));

        // Halfway both are half visible, the new one still a little small.
        let middle = fixture.shown(fixture.at(1250));
        assert!(close(track(&middle, "a").2, 0.5));
        let (position, side, alpha) = track(&middle, "y");
        assert!(close(position, 0.0) && close(side, 0.95) && close(alpha, 0.5));
        assert!(close(track(&middle, "x").0, -0.95));

        let end = fixture.shown(fixture.at(1600));
        let (position, side, alpha) = track(&end, "y");
        assert!(close(position, 0.0) && close(side, 1.0) && close(alpha, 1.0));
        assert!(end.iter().all(|(track, ..)| *track != "a"));
        assert!(!fixture.scene.is_animating(fixture.at(1600)));
    }

    #[test]
    fn stopping_fades_the_covers_out() {
        let mut fixture = Fixture::new(&["p", "a", "n"]);
        fixture.rests("p", "a", "n");
        fixture
            .scene
            .set_tracks(None, None, None, 0, fixture.at(1000));

        assert!(fixture.scene.is_animating(fixture.at(1000)));
        assert_eq!(fixture.shown(fixture.at(1000)).len(), 3);
        let middle = fixture.shown(fixture.at(1250));
        assert!(middle.iter().all(|(.., alpha)| close(*alpha, 0.5)));
        assert!(fixture.shown(fixture.at(1600)).is_empty());
        assert!(!fixture.scene.is_animating(fixture.at(1600)));
    }

    #[test]
    fn pausing_shrinks_only_the_current_cover_with_an_overshoot() {
        let mut fixture = Fixture::new(&["p", "a", "n"]);
        fixture.rests("p", "a", "n");
        fixture.scene.set_playing(true, fixture.at(0));
        assert!(
            fixture
                .shown(fixture.at(0))
                .iter()
                .all(|(track, ..)| *track != "?")
        );

        fixture.scene.set_playing(false, fixture.at(1000));
        assert!(fixture.scene.is_animating(fixture.at(1000)));
        assert!(close(track(&fixture.shown(fixture.at(1000)), "a").1, 1.0));

        let mut smallest = 1.0f32;
        for ms in 0..=600 {
            let shown = fixture.shown(fixture.at(1000 + ms));
            let (position, side, ..) = track(&shown, "a");
            assert!(close(position, 0.0));
            smallest = smallest.min(side);
            // The neighbours keep their size and place.
            assert!(close(track(&shown, "p").1, NEIGHBOUR_SCALE));
            assert!(close(track(&shown, "n").1, NEIGHBOUR_SCALE));
        }
        // `Curves.easeOutBack` overshoots its target before settling on it.
        assert!(smallest < PAUSED_SCALE, "smallest {smallest}");
        assert!(close(
            track(&fixture.shown(fixture.at(1600)), "a").1,
            PAUSED_SCALE
        ));
        assert!(!fixture.scene.is_animating(fixture.at(1600)));

        // Playing again grows it back.
        fixture.scene.set_playing(true, fixture.at(2000));
        assert!(close(track(&fixture.shown(fixture.at(2600)), "a").1, 1.0));
    }

    #[test]
    fn the_same_track_only_refreshes_its_neighbours() {
        let mut fixture = Fixture::new(&["q", "p", "a", "n"]);
        fixture.rests("p", "a", "n");
        fixture.scene.set_tracks(
            Some(slot("q")),
            Some(slot("a")),
            Some(slot("n")),
            0,
            fixture.at(1000),
        );

        let shown = fixture.shown(fixture.at(1000));
        assert!(close(track(&shown, "q").0, -1.0));
        assert!(shown.iter().all(|(track, ..)| *track != "p"));
        assert!(!fixture.scene.is_animating(fixture.at(1000)));
    }

    #[test]
    fn a_cover_arriving_late_replaces_its_placeholder() {
        let mut fixture = Fixture::new(&["a"]);
        fixture.scene.set_tracks(
            Some(slot("p")),
            Some(slot("a")),
            Some(slot("n")),
            0,
            fixture.at(0),
        );
        let before = fixture.shown(fixture.at(0));
        assert_eq!(before.iter().filter(|(track, ..)| *track == "?").count(), 2);
        assert!(
            !fixture
                .scene
                .has_cover(&slot("p").cover.expect("a cover key"))
        );

        fixture.decode("p");
        let after = fixture.shown(fixture.at(0));
        assert_eq!(after.iter().filter(|(track, ..)| *track == "p").count(), 1);
        assert_eq!(after.iter().filter(|(track, ..)| *track == "?").count(), 1);
    }

    #[test]
    fn decoding_never_holds_the_carousel() {
        let carousel = Mutex::new(Carousel::new());
        carousel.lock().queue_cover("a://cover", vec![1]);
        carousel.lock().queue_cover("b://cover", vec![2]);
        Carousel::decode_pending(&carousel, Instant::now(), |key, bytes| {
            // A decode takes tens of milliseconds. The window asks for the
            // carousel meanwhile and must not wait for it, and the results
            // have to go back in: the carousel cannot be locked throughout.
            assert!(
                carousel.try_lock().is_some(),
                "the carousel is locked while {key} decodes"
            );
            assert_eq!(bytes.len(), 1, "{key}");
            Some(MipImage::from_premultiplied_bgra(2, 2, vec![0; 16]).expect("a 2x2 cover"))
        });
        assert!(carousel.lock().has_cover("a://cover"));
        assert!(carousel.lock().has_cover("b://cover"));

        // What cannot be decoded is dropped and remembered for a cooldown,
        // then may be retried (the failure may have been a partial file).
        carousel.lock().queue_cover("c://cover", vec![3]);
        let failed_at = Instant::now();
        Carousel::decode_pending(&carousel, failed_at, |_, _| None);
        assert!(!carousel.lock().has_cover("c://cover"));
        let cooldown = Duration::from_secs(60);
        assert!(carousel.lock().cover_failed(
            "c://cover",
            failed_at + Duration::from_secs(30),
            cooldown
        ));
        assert!(!carousel.lock().cover_failed(
            "c://cover",
            failed_at + Duration::from_secs(61),
            cooldown
        ));
        assert_eq!(carousel.lock().failed_at("c://cover"), Some(failed_at));
        assert!(carousel.lock().take_pending_covers().is_empty());
    }

    #[test]
    fn clearing_drops_the_strip_without_a_trace() {
        let mut fixture = Fixture::new(&["p", "a", "n"]);
        fixture.rests("p", "a", "n");
        fixture.scene.clear();
        assert!(fixture.scene.sample(fixture.at(0)).sprites.is_empty());
        assert!(!fixture.scene.is_animating(fixture.at(0)));
    }

    #[test]
    fn a_cover_without_artwork_shows_a_tile() {
        let mut scene = Carousel::new();
        let bare = Slot {
            track_id: "a".into(),
            cover: None,
        };
        scene.set_tracks(None, Some(bare), None, 0, Instant::now());
        assert_eq!(scene.sample(Instant::now()).sprites.len(), 1);
    }

    #[test]
    fn the_cover_cache_keeps_what_is_on_screen() {
        let mut fixture = Fixture::new(&["p", "a", "n"]);
        fixture.rests("p", "a", "n");
        for extra in 0..(COVER_CACHE_SIZE * 2) {
            let track: &'static str = Box::leak(format!("extra{extra}").into_boxed_str());
            fixture.decode(track);
            fixture.scene.tidy(fixture.at(0));
            assert!(
                fixture
                    .scene
                    .has_cover(&slot("p").cover.expect("a cover key"))
            );
            assert!(
                fixture
                    .scene
                    .has_cover(&slot("a").cover.expect("a cover key"))
            );
            assert!(
                fixture
                    .scene
                    .has_cover(&slot("n").cover.expect("a cover key"))
            );
        }
        // The oldest extras were forgotten, the newest are still around.
        assert!(
            !fixture
                .scene
                .has_cover(&slot("extra0").cover.expect("a cover key"))
        );
        assert!(
            fixture.scene.has_cover(
                &slot(&format!("extra{}", COVER_CACHE_SIZE * 2 - 1))
                    .cover
                    .expect("a cover key")
            )
        );
    }

    #[test]
    fn a_cover_is_drawn_rounded_on_a_transparent_frame() {
        let (width, height) = (200u32, 200u32);
        let frame = Frame {
            sprites: vec![Sprite {
                image: Some(artwork()),
                x: 0.0,
                y: 0.0,
                side: 1.0,
                alpha: 1.0,
                dim: 1.0,
            }],
        };
        let mut pixels = vec![9u8; (width * height * 4) as usize];
        paint(&frame, width, height, &mut pixels);

        let at = |x: usize, y: usize| -> [u8; 4] {
            let i = (y * width as usize + x) * 4;
            pixels[i..i + 4].try_into().expect("four bytes")
        };
        let half = (centre_cover(width, height) * height as f32 / 2.0) as usize;
        let centre = width as usize / 2;

        // Opaque (premultiplied) red in the middle and along the edges.
        assert_eq!(at(centre, centre), [0, 0, 255, 255]);
        assert_eq!(at(centre, centre - half + 1), [0, 0, 255, 255]);
        // The frame around the cover and the cover's rounded corner stay clear.
        assert_eq!(at(0, 0), [0, 0, 0, 0]);
        assert_eq!(at(centre - half, centre - half), [0, 0, 0, 0]);
    }

    #[test]
    fn neighbours_run_off_the_frame_edges() {
        let shapes = [
            (268u32, 164u32),
            (512, 288),
            (164, 164),
            (120, 164),
            (1000, 100),
            (80, 400),
        ];
        for (width, height) in shapes {
            let unit = centre_cover(width, height) * height as f32;
            assert!(unit <= height as f32 + 0.001, "{width}x{height}");
            assert!(unit <= width as f32 + 0.001, "{width}x{height}");
        }

        // The current cover fills the height and the frame edge lands on the
        // left neighbour's artwork: it has run off the frame instead of ending
        // inside it.
        let (width, height) = (268u32, 164u32);
        let frame = Frame {
            sprites: [-1.0, 0.0, 1.0]
                .into_iter()
                .map(|position| Sprite {
                    image: Some(artwork()),
                    x: position * PITCH,
                    y: 0.0,
                    side: if position == 0.0 {
                        1.0
                    } else {
                        NEIGHBOUR_SCALE
                    },
                    alpha: 1.0,
                    dim: 1.0,
                })
                .collect(),
        };
        let mut pixels = vec![0u8; (width * height * 4) as usize];
        paint(&frame, width, height, &mut pixels);
        let alpha_at = |x: usize, y: usize| pixels[(y * width as usize + x) * 4 + 3];
        let middle = height as usize / 2;
        assert_eq!(alpha_at(width as usize / 2, middle), 255);
        assert_eq!(alpha_at(0, middle), 255, "left neighbour cut at the edge");
        assert_eq!(
            alpha_at(width as usize - 1, middle),
            255,
            "right neighbour cut"
        );
        assert_eq!(alpha_at(0, 0), 0);
        assert_eq!(alpha_at(width as usize - 1, 0), 0);
    }

    #[test]
    fn a_dimmed_cover_is_darker_but_just_as_opaque() {
        let frame = Frame {
            sprites: vec![Sprite {
                image: Some(artwork()),
                x: 0.0,
                y: 0.0,
                side: 1.0,
                alpha: 1.0,
                dim: 0.5,
            }],
        };
        let (width, height) = (64u32, 64u32);
        let mut pixels = vec![0u8; (width * height * 4) as usize];
        paint(&frame, width, height, &mut pixels);
        let middle = (height as usize / 2 * width as usize + width as usize / 2) * 4;
        assert_eq!(pixels[middle + 2], 128);
        assert_eq!(pixels[middle + 3], 255);
    }

    #[test]
    fn covers_on_top_of_each_other_blend() {
        let sprite = Sprite {
            image: Some(artwork()),
            x: 0.0,
            y: 0.0,
            side: 1.0,
            alpha: 0.5,
            dim: 1.0,
        };
        let frame = Frame {
            sprites: vec![sprite.clone(), sprite],
        };
        let (width, height) = (64u32, 64u32);
        let mut pixels = vec![0u8; (width * height * 4) as usize];
        paint(&frame, width, height, &mut pixels);
        let middle = (height as usize / 2 * width as usize + width as usize / 2) * 4;
        assert_eq!(&pixels[middle..middle + 4], &[0, 0, 192, 192]);
    }

    #[test]
    fn mips_average_the_block_under_them_down_to_one_texel() {
        // One quadrant is opaque red, the rest transparent.
        let mut px = vec![0u8; 4 * 4 * 4];
        for i in 0..16 {
            if i / 4 >= 2 && i % 4 >= 2 {
                px[i * 4..i * 4 + 4].copy_from_slice(&[0, 0, 255, 255]);
            }
        }
        let image = MipImage::from_premultiplied_bgra(4, 4, px).expect("a 4x4 cover");
        let sides: Vec<(u32, u32)> = image.levels.iter().map(|l| (l.width, l.height)).collect();
        assert_eq!(sides, vec![(4, 4), (2, 2), (1, 1)]);
        assert_eq!(image.levels[1].px[0..4], [0, 0, 0, 0]);
        assert_eq!(image.levels[1].px[12..16], [0, 0, 255, 255]);
        assert_eq!(image.levels[2].px, [0, 0, 64, 64]);
    }

    #[test]
    fn odd_sized_and_single_pixel_covers_build_a_chain() {
        let single = MipImage::from_premultiplied_bgra(1, 1, vec![1, 2, 3, 4]).expect("1x1");
        assert_eq!(single.levels.len(), 1);
        let strip = MipImage::from_premultiplied_bgra(5, 1, vec![10; 20]).expect("5x1");
        assert_eq!(strip.levels.len(), 4);
        assert!(MipImage::from_premultiplied_bgra(0, 4, Vec::new()).is_none());
        assert!(MipImage::from_premultiplied_bgra(4, 4, vec![0; 60]).is_none());
    }
}
