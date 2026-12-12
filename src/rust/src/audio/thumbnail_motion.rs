//! Easing curves and springs for the taskbar preview, ported from the Flutter
//! UI it sits next to, so the preview animates exactly like the covers inside
//! the app. Every item names the Dart source it mirrors: change both together.

use std::time::{Duration, Instant};

/// Flutter's `Cubic`: a Bézier from (0, 0) to (1, 1) whose first control
/// point `(a, b)` is tangent to the start and whose second `(c, d)` to the end.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cubic {
    a: f32,
    b: f32,
    c: f32,
    d: f32,
}

impl Cubic {
    pub const fn new(a: f32, b: f32, c: f32, d: f32) -> Self {
        Self { a, b, c, d }
    }

    /// `Curves.Cubic.transformInternal`: find the parameter whose `x` is `t`
    /// by bisection, with Flutter's 0.001 error bound, and read `y` there.
    pub fn transform(self, t: f32) -> f32 {
        if t <= 0.0 {
            return 0.0;
        }
        if t >= 1.0 {
            return 1.0;
        }
        let (mut start, mut end) = (0.0f32, 1.0f32);
        // Ten halvings bring the bracket below the error bound.
        for _ in 0..10 {
            let midpoint = (start + end) / 2.0;
            if self.evaluate(self.a, self.c, midpoint) < t {
                start = midpoint;
            } else {
                end = midpoint;
            }
        }
        self.evaluate(self.b, self.d, (start + end) / 2.0)
    }

    #[inline]
    fn evaluate(self, p: f32, q: f32, m: f32) -> f32 {
        3.0 * p * (1.0 - m) * (1.0 - m) * m + 3.0 * q * (1.0 - m) * m * m + m * m * m
    }
}

/// A Flutter curve: `Curves.linear`, or one of its `Cubic`s.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Curve {
    Linear,
    Cubic(Cubic),
}

impl Curve {
    pub fn transform(self, t: f32) -> f32 {
        match self {
            Self::Linear => t.clamp(0.0, 1.0),
            Self::Cubic(cubic) => cubic.transform(t),
        }
    }
}

/// `Curves.linear`.
pub const LINEAR: Curve = Curve::Linear;
/// `Curves.easeOutCubic`.
pub const EASE_OUT_CUBIC: Curve = Curve::Cubic(Cubic::new(0.215, 0.61, 0.355, 1.0));
/// `Curves.easeOutBack`: overshoots its target once before settling on it.
pub const EASE_OUT_BACK: Curve = Curve::Cubic(Cubic::new(0.175, 0.885, 0.32, 1.275));

/// A value interpolated from `from` to `to`, the way `AnimationController.animateTo` drives it.
#[derive(Clone, Copy, Debug)]
pub struct Tween {
    from: f32,
    to: f32,
    duration: Duration,
    curve: Curve,
}

impl Tween {
    pub const fn new(from: f32, to: f32, duration: Duration, curve: Curve) -> Self {
        Self {
            from,
            to,
            duration,
            curve,
        }
    }

    /// `_InterpolationSimulation.x`.
    pub fn at(&self, elapsed: Duration) -> f32 {
        if self.duration.is_zero() {
            return self.to;
        }
        let t = (elapsed.as_secs_f32() / self.duration.as_secs_f32()).clamp(0.0, 1.0);
        self.from + (self.to - self.from) * self.curve.transform(t)
    }

    /// `_InterpolationSimulation.isDone`.
    pub fn is_done(&self, elapsed: Duration) -> bool {
        elapsed > self.duration
    }
}

/// Flutter's `SpringDescription`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spring {
    pub mass: f32,
    pub stiffness: f32,
    pub damping: f32,
}

/// Flutter's `Tolerance`: how close a simulation may stay from its target to count as arrived.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tolerance {
    pub distance: f32,
    pub velocity: f32,
}

/// Closed-form solution of one underdamped spring release, Flutter's
/// `_SpringSolution` for the `SpringSimulation` the swipe uses. Only the
/// underdamped case exists: `kCoverSwipeExpandSpring` is the one spring, and
/// the critical/overdamped branches had no caller.
#[derive(Clone, Copy, Debug)]
struct Solution {
    w: f32,
    r: f32,
    c1: f32,
    c2: f32,
}

impl Solution {
    fn new(spring: Spring, distance: f32) -> Self {
        let Spring {
            mass,
            stiffness,
            damping,
        } = spring;
        debug_assert!(
            damping * damping < 4.0 * mass * stiffness,
            "only the underdamped swipe spring is used"
        );
        let w = (4.0 * mass * stiffness - damping * damping).sqrt() / (2.0 * mass);
        let r = -(damping / 2.0 / mass);
        // Zero initial velocity: c2 = (0 - r * distance) / w.
        Self {
            w,
            r,
            c1: distance,
            c2: -r * distance / w,
        }
    }

    /// Displacement from the spring's end position: `e^(rt) (c1 cos(wt) + c2 sin(wt))`.
    fn x(&self, t: f32) -> f32 {
        (self.r * t).exp() * (self.c1 * (self.w * t).cos() + self.c2 * (self.w * t).sin())
    }

    /// `_SpringSolution.dx`.
    fn dx(&self, t: f32) -> f32 {
        let power = (self.r * t).exp();
        let cosine = (self.w * t).cos();
        let sine = (self.w * t).sin();
        power * (self.c2 * self.w * cosine - self.c1 * self.w * sine)
            + self.r * power * (self.c2 * sine + self.c1 * cosine)
    }
}

/// Flutter's `SpringSimulation` with `snapToEnd`: once the spring is within
/// `tolerance` of its end it reports exactly the end position.
#[derive(Clone, Copy, Debug)]
pub struct SpringMotion {
    end: f32,
    solution: Solution,
    tolerance: Tolerance,
}

impl SpringMotion {
    pub fn new(spring: Spring, start: f32, end: f32, tolerance: Tolerance) -> Self {
        Self {
            end,
            solution: Solution::new(spring, start - end),
            tolerance,
        }
    }

    /// `SpringSimulation.isDone`.
    pub fn is_done(&self, elapsed: Duration) -> bool {
        let t = elapsed.as_secs_f32();
        near_zero(self.solution.x(t), self.tolerance.distance)
            && near_zero(self.solution.dx(t), self.tolerance.velocity)
    }

    /// `SpringSimulation.x`.
    pub fn at(&self, elapsed: Duration) -> f32 {
        if self.is_done(elapsed) {
            return self.end;
        }
        self.end + self.solution.x(elapsed.as_secs_f32())
    }
}

/// Flutter's `nearZero`.
fn near_zero(value: f32, epsilon: f32) -> bool {
    value.abs() <= epsilon
}

/// Whatever drives a value: a timed curve or a spring.
#[derive(Clone, Copy, Debug)]
pub enum Motion {
    Tween(Tween),
    Spring(SpringMotion),
}

impl Motion {
    fn at(&self, elapsed: Duration) -> f32 {
        match self {
            Self::Tween(tween) => tween.at(elapsed),
            Self::Spring(spring) => spring.at(elapsed),
        }
    }

    fn is_done(&self, elapsed: Duration) -> bool {
        match self {
            Self::Tween(tween) => tween.is_done(elapsed),
            Self::Spring(spring) => spring.is_done(elapsed),
        }
    }
}

/// A motion started at a known instant.
#[derive(Clone, Copy, Debug)]
pub struct Running {
    motion: Motion,
    started: Instant,
}

impl Running {
    pub fn tween(tween: Tween, started: Instant) -> Self {
        Self {
            motion: Motion::Tween(tween),
            started,
        }
    }

    pub fn spring(spring: SpringMotion, started: Instant) -> Self {
        Self {
            motion: Motion::Spring(spring),
            started,
        }
    }

    pub fn value(&self, now: Instant) -> f32 {
        self.motion.at(now.duration_since(self.started))
    }

    pub fn is_done(&self, now: Instant) -> bool {
        self.motion.is_done(now.duration_since(self.started))
    }
}

/// `stablePlayingDelay`: how long a reported pause has to last before the UI
/// believes it, because a track switch reports `false` for a moment.
pub const STABLE_PLAYING_DELAY: Duration = Duration::from_secs(1);

/// `stablePlayingSignal`: the play state the cover animations follow. A pause
/// that was asked for shows at once; any other `false` only counts once it
/// outlives [`STABLE_PLAYING_DELAY`], so the cover does not flinch on every
/// track switch.
#[derive(Debug, Default)]
pub struct StablePlaying {
    playing: bool,
    deadline: Option<Instant>,
}

impl StablePlaying {
    pub fn get(&self) -> bool {
        self.playing
    }

    /// Feeds the raw engine state; `requested` is whether playback is held by
    /// an explicit pause. Returns the smoothed value when it just changed.
    pub fn update(&mut self, playing: bool, requested: bool, now: Instant) -> Option<bool> {
        if playing {
            self.deadline = None;
            return self.set(true);
        }
        if !self.playing {
            return None;
        }
        if requested {
            self.deadline = None;
            return self.set(false);
        }
        // Like the Dart debouncer's `runOnce`: repeated `false` reports must
        // not restart the countdown.
        self.deadline.get_or_insert(now + STABLE_PLAYING_DELAY);
        None
    }

    /// When a pending pause becomes visible, if one is pending.
    pub fn deadline(&self) -> Option<Instant> {
        self.deadline
    }

    /// Applies a deadline that has passed. Returns the smoothed value when it just changed.
    pub fn expire(&mut self, now: Instant) -> Option<bool> {
        if self.deadline.is_some_and(|deadline| deadline <= now) {
            self.deadline = None;
            return self.set(false);
        }
        None
    }

    fn set(&mut self, value: bool) -> Option<bool> {
        (self.playing != value).then(|| {
            self.playing = value;
            value
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-3
    }

    #[test]
    fn curves_start_and_end_on_their_endpoints() {
        for curve in [LINEAR, EASE_OUT_CUBIC, EASE_OUT_BACK] {
            assert_eq!(curve.transform(0.0), 0.0);
            assert_eq!(curve.transform(1.0), 1.0);
            assert_eq!(curve.transform(-0.5), 0.0);
            assert_eq!(curve.transform(1.5), 1.0);
        }
        assert!(close(LINEAR.transform(0.37), 0.37));
    }

    #[test]
    fn cubic_solves_the_bezier_for_y() {
        // easeOutCubic at x = 0.5 is its documented midpoint, 0.875.
        assert!(close(EASE_OUT_CUBIC.transform(0.5), 0.875));
        // A linear Bézier must still come out linear.
        let diagonal = Curve::Cubic(Cubic::new(1.0 / 3.0, 1.0 / 3.0, 2.0 / 3.0, 2.0 / 3.0));
        for step in 1..10 {
            let t = step as f32 / 10.0;
            assert!(close(diagonal.transform(t), t));
        }
    }

    #[test]
    fn ease_out_back_overshoots_once() {
        let peak = (1..100)
            .map(|step| EASE_OUT_BACK.transform(step as f32 / 100.0))
            .fold(0.0f32, f32::max);
        assert!(peak > 1.08 && peak < 1.1, "peak {peak}");
        assert!(EASE_OUT_BACK.transform(0.2) > EASE_OUT_CUBIC.transform(0.2));
    }

    #[test]
    fn tween_runs_along_its_curve() {
        let start = Instant::now();
        let tween = Running::tween(
            Tween::new(1.0, 0.92, Duration::from_millis(400), LINEAR),
            start,
        );
        assert!(close(tween.value(start), 1.0));
        assert!(!tween.is_done(start));
        assert!(!tween.is_done(start + Duration::from_millis(400)));
        assert!(close(tween.value(start + Duration::from_millis(200)), 0.96));
        assert!(tween.is_done(start + Duration::from_millis(401)));
        assert!(close(tween.value(start + Duration::from_secs(5)), 0.92));
    }

    #[test]
    fn a_zero_length_tween_lands_on_its_target() {
        let tween = Tween::new(1.0, 0.0, Duration::ZERO, LINEAR);
        assert!(close(tween.at(Duration::ZERO), 0.0));
    }

    #[test]
    fn swipe_spring_settles_like_the_full_player_slide() {
        // `kCoverSwipeExpandSpring`, tolerance of `kCoverSwipeSettleTolerance`
        // for a 400 px cover.
        let spring = Spring {
            mass: 1.0,
            stiffness: 420.0,
            damping: 38.0,
        };
        let tolerance = Tolerance {
            distance: 0.5 / 400.0,
            velocity: 24.0 / 400.0,
        };
        let motion = SpringMotion::new(spring, 1.0, 0.0, tolerance);

        assert!(close(motion.at(Duration::ZERO), 1.0));
        assert!(!motion.is_done(Duration::ZERO));
        let mut previous = 1.0f32;
        for ms in 1..=450 {
            let value = motion.at(Duration::from_millis(ms));
            assert!(value <= previous + 1e-5, "not monotonic at {ms} ms");
            previous = value;
        }
        // Fast start, slow arrival: a third of the way in 100 ms, nearly
        // there at 200 ms, then a long tail.
        assert!(motion.at(Duration::from_millis(100)) < 0.4);
        assert!(motion.at(Duration::from_millis(200)) < 0.07);
        assert!(!motion.is_done(Duration::from_millis(300)));
        assert!(motion.is_done(Duration::from_millis(450)));
        assert_eq!(motion.at(Duration::from_millis(450)), 0.0);
    }

    #[test]
    fn a_loosely_damped_spring_bounces_and_still_settles() {
        let spring = Spring {
            mass: 1.0,
            stiffness: 420.0,
            damping: 10.0,
        };
        let tolerance = Tolerance {
            distance: 1e-3,
            velocity: 1e-3,
        };
        let motion = SpringMotion::new(spring, 1.0, 0.0, tolerance);
        let mut bounces = 0;
        let mut previous = 1.0f32;
        for ms in 0..=3000 {
            let value = motion.at(Duration::from_millis(ms));
            assert!(value.abs() <= 1.05, "at {ms} ms");
            if (value < 0.0) != (previous < 0.0) {
                bounces += 1;
            }
            previous = value;
        }
        assert!(bounces >= 2, "bounced {bounces} times");
        assert!(motion.is_done(Duration::from_secs(3)));
        assert_eq!(motion.at(Duration::from_secs(3)), 0.0);
    }

    #[test]
    fn stable_playing_ignores_the_blip_of_a_track_switch() {
        let t0 = Instant::now();
        let mut stable = StablePlaying::default();
        assert_eq!(stable.update(false, false, t0), None);
        assert_eq!(stable.update(true, false, t0), Some(true));

        assert_eq!(stable.update(false, false, t0), None);
        assert!(stable.get());
        assert_eq!(stable.deadline(), Some(t0 + STABLE_PLAYING_DELAY));
        // Repeated `false` reports keep the first countdown.
        assert_eq!(
            stable.update(false, false, t0 + Duration::from_millis(600)),
            None
        );
        assert_eq!(stable.deadline(), Some(t0 + STABLE_PLAYING_DELAY));
        assert_eq!(stable.expire(t0 + Duration::from_millis(600)), None);
        // Playback resumes inside the window: the pause never becomes visible.
        assert_eq!(
            stable.update(true, false, t0 + Duration::from_millis(900)),
            None
        );
        assert!(stable.get());
        assert_eq!(stable.deadline(), None);
        assert_eq!(stable.expire(t0 + Duration::from_secs(30)), None);
        assert!(stable.get());
    }

    #[test]
    fn stable_playing_shows_a_lasting_pause_after_the_delay() {
        let t0 = Instant::now();
        let mut stable = StablePlaying::default();
        stable.update(true, false, t0);
        assert_eq!(stable.update(false, false, t0), None);
        assert_eq!(
            stable.expire(t0 + STABLE_PLAYING_DELAY - Duration::from_millis(1)),
            None
        );
        assert!(stable.get());
        assert_eq!(stable.expire(t0 + STABLE_PLAYING_DELAY), Some(false));
        assert!(!stable.get());
        assert_eq!(stable.deadline(), None);
    }

    #[test]
    fn stable_playing_shows_a_requested_pause_at_once() {
        let t0 = Instant::now();
        let mut stable = StablePlaying::default();
        stable.update(true, false, t0);
        assert_eq!(stable.update(false, true, t0), Some(false));
        assert!(!stable.get());
        assert_eq!(stable.deadline(), None);
        // A pause while already paused is not a change.
        assert_eq!(stable.update(false, true, t0), None);
        assert_eq!(stable.update(true, true, t0), Some(true));
    }
}
