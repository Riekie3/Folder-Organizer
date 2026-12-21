//! Animation gatekeeper, WPF-equivalent easing curves, and timer-driven scalar
//! animation tracks.
//!
//! Ports `Services/AnimationService.cs` and `Themes/AnimationHelper.cs`.
//! Driven by a Win32 `SetTimer` only while at least one track is active,
//! so idle windows wake zero times per second.

use std::collections::BTreeMap;
use std::f64::consts::PI;
use std::time::Instant;

use gf_core::model::{AnimationCategory, AnimationSettings};

use crate::window::WindowContext;

/// Win32 timer ID used by [`Animator`] while tracks are running.
pub const ANIM_TIMER_ID: usize = 0x4746_0102;
/// The least one frame moves an animation on, in milliseconds (60 Hz).
pub const ANIM_TICK_MS: u32 = 16;
/// Period of the timers that drive animations. Windows rounds a period up to
/// its 15.6 ms clock tick, so 16 ms would skip every other tick and run at an
/// uneven 40 Hz. Anything shorter gives one frame per tick.
pub const FRAME_TIMER_MS: u32 = 10;
/// The most one frame may move an animation on, so a slow frame does not make
/// it jump to its end.
const MAX_FRAME_MS: f64 = 33.0;

/// Roughly a desktop folder's width against the popup card's (`AnimationHelper.PopupStartScale`).
pub const POPUP_START_SCALE: f64 = 0.14;

/// Abstraction over Windows' "Animation effects" setting for deterministic testing.
pub trait SystemMotion {
    fn client_area_animation(&self) -> bool;
}

/// Real Windows motion query backed by `SPI_GETCLIENTAREAANIMATION`.
#[derive(Clone, Copy, Debug, Default)]
pub struct WindowsSystemMotion;

impl SystemMotion for WindowsSystemMotion {
    fn client_area_animation(&self) -> bool {
        gf_win::capture::is_client_area_animation_enabled()
    }
}

/// Central animation resolution service matching `Services/AnimationService.cs`.
#[derive(Clone, Debug)]
pub struct AnimationService<M: SystemMotion = WindowsSystemMotion> {
    system: M,
    settings: AnimationSettings,
}

impl Default for AnimationService<WindowsSystemMotion> {
    fn default() -> Self {
        Self::new()
    }
}

impl AnimationService<WindowsSystemMotion> {
    pub fn new() -> Self {
        Self::with_system(WindowsSystemMotion)
    }
}

impl<M: SystemMotion> AnimationService<M> {
    pub fn with_system(system: M) -> Self {
        Self {
            system,
            settings: AnimationSettings::default(),
        }
    }

    pub fn settings(&self) -> &AnimationSettings {
        &self.settings
    }

    pub fn set_settings(&mut self, settings: AnimationSettings) {
        self.settings = settings;
    }

    /// True when `category` should animate given global, reduced-motion, and
    /// per-category settings.
    pub fn should_animate(&self, category: AnimationCategory) -> bool {
        if !self.settings.global_enabled {
            return false;
        }
        if self.settings.follow_windows && !self.system.client_area_animation() {
            return false;
        }
        self.settings.is_category_enabled(category)
    }

    /// Scales `base_ms` by `1 / clamp(speed_multiplier, 0.25, 3.0)` with a
    /// 10 ms floor, or returns `0.0` when `category` should not animate.
    pub fn duration_ms(&self, base_ms: f64, category: AnimationCategory) -> f64 {
        if !self.should_animate(category) {
            return 0.0;
        }
        let mult = self.settings.speed_multiplier.clamp(0.25, 3.0);
        (base_ms / mult).max(10.0)
    }
}

/// Easing curves ported from `Themes/AnimationHelper.cs`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Ease {
    Linear,
    #[default]
    CubicOut,
    CubicIn,
    /// WPF `BackEase { EasingMode = EaseOut, Amplitude }`.
    BackOut {
        amplitude: f64,
    },
    /// WPF `SineEase { EasingMode = EaseInOut }`.
    SineInOut,
}

impl Ease {
    /// Evaluates the easing function for normalized progress `t` in `0.0..=1.0`.
    pub fn sample(self, t: f64) -> f64 {
        let t = t.clamp(0.0, 1.0);
        match self {
            Self::Linear => t,
            Self::CubicOut => {
                let u = 1.0 - t;
                1.0 - u * u * u
            }
            Self::CubicIn => t * t * t,
            Self::BackOut { amplitude } => {
                // WPF BackEase EaseInCore(x) = x^3 - x * amplitude * sin(x * PI)
                // EaseOut(t) = 1 - EaseInCore(1 - t)
                let u = 1.0 - t;
                let a = amplitude.max(0.0);
                1.0 - (u * u * u - u * a * (u * PI).sin())
            }
            Self::SineInOut => 0.5 * (1.0 - (PI * t).cos()),
        }
    }
}

/// One active scalar animation track.
pub struct Track {
    from: f64,
    to: f64,
    duration_ms: f64,
    delay_ms: f64,
    elapsed_ms: f64,
    ease: Ease,
    auto_reverse: bool,
    current: f64,
    finished: bool,
    on_completed: Option<Box<dyn FnOnce()>>,
}

impl Track {
    /// Starts a track from `from` to `to` over `duration_ms`. If `duration_ms <= 0.0`,
    /// the track finishes immediately at its final value.
    pub fn new(from: f64, to: f64, duration_ms: f64, ease: Ease) -> Self {
        let mut track = Self {
            from,
            to,
            duration_ms: duration_ms.max(0.0),
            delay_ms: 0.0,
            elapsed_ms: 0.0,
            ease,
            auto_reverse: false,
            current: from,
            finished: false,
            on_completed: None,
        };
        if track.duration_ms <= 0.0 {
            track.current = to;
            track.finished = true;
        }
        track
    }

    pub fn with_delay(mut self, delay_ms: f64) -> Self {
        self.delay_ms = delay_ms.max(0.0);
        self
    }

    pub fn with_auto_reverse(mut self, auto_reverse: bool) -> Self {
        self.auto_reverse = auto_reverse;
        if self.finished && auto_reverse {
            self.current = self.from;
        }
        self
    }

    pub fn with_on_completed(mut self, cb: impl FnOnce() + 'static) -> Self {
        self.on_completed = Some(Box::new(cb));
        self
    }

    pub fn value(&self) -> f64 {
        self.current
    }

    pub fn is_finished(&self) -> bool {
        self.finished
    }

    /// Advances the track by `dt_ms` milliseconds and returns `true` if finished.
    pub fn advance(&mut self, dt_ms: f64) -> bool {
        if self.finished {
            return true;
        }
        self.elapsed_ms += dt_ms.max(0.0);
        if self.elapsed_ms < self.delay_ms {
            self.current = self.from;
            return false;
        }
        let active = self.elapsed_ms - self.delay_ms;
        let total = if self.auto_reverse {
            self.duration_ms * 2.0
        } else {
            self.duration_ms
        };
        if active >= total {
            self.current = if self.auto_reverse {
                self.from
            } else {
                self.to
            };
            self.finished = true;
            return true;
        }
        let raw_t = if self.auto_reverse {
            if active <= self.duration_ms {
                active / self.duration_ms
            } else {
                1.0 - (active - self.duration_ms) / self.duration_ms
            }
        } else {
            active / self.duration_ms
        };
        let eased = self.ease.sample(raw_t);
        self.current = self.from + (self.to - self.from) * eased;
        false
    }

    fn take_completed(&mut self) -> Option<Box<dyn FnOnce()>> {
        self.on_completed.take()
    }
}

/// Manages a window's active animation tracks, driving [`ANIM_TIMER_ID`] at
/// 16 ms only while at least one track is running.
#[derive(Default)]
pub struct Animator {
    tracks: BTreeMap<u64, Track>,
    values: BTreeMap<u64, f64>,
    timer_running: bool,
    last_frame: Option<Instant>,
}

impl Animator {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_active(&self) -> bool {
        !self.tracks.is_empty()
    }

    pub fn timer_running(&self) -> bool {
        self.timer_running
    }

    /// Reads the current value of `key` (either from an active track or the
    /// last held value), falling back to `default`.
    pub fn value(&self, key: u64, default: f64) -> f64 {
        if let Some(track) = self.tracks.get(&key) {
            track.value()
        } else {
            self.values.get(&key).copied().unwrap_or(default)
        }
    }

    /// Sets `key` immediately and cancels any running track for `key`.
    pub fn set_immediate(&mut self, key: u64, value: f64, window: Option<&WindowContext>) {
        self.tracks.remove(&key);
        self.values.insert(key, value);
        self.sync_timer(window);
    }

    /// Starts (or replaces) an animation track under `key`. If the track is
    /// already finished (e.g. animations disabled), snaps immediately and fires
    /// its completion callback without starting the timer.
    pub fn start(&mut self, key: u64, mut track: Track, window: Option<&WindowContext>) {
        if track.is_finished() {
            self.tracks.remove(&key);
            self.values.insert(key, track.value());
            self.sync_timer(window);
            if let Some(cb) = track.take_completed() {
                cb();
            }
            return;
        }
        self.values.insert(key, track.value());
        self.tracks.insert(key, track);
        self.sync_timer(window);
    }

    /// Starts a fade track over `(from, to)` (`AnimationHelper.Fade`).
    pub fn fade<M: SystemMotion>(
        &mut self,
        service: &AnimationService<M>,
        key: u64,
        range: (f64, f64),
        base_ms: f64,
        category: AnimationCategory,
        window: Option<&WindowContext>,
    ) {
        let dur = service.duration_ms(base_ms, category);
        self.start(
            key,
            Track::new(range.0, range.1, dur, Ease::CubicOut),
            window,
        );
    }

    /// Starts a scale track over `(from, to)` (`AnimationHelper.Scale`).
    pub fn scale<M: SystemMotion>(
        &mut self,
        service: &AnimationService<M>,
        key: u64,
        range: (f64, f64),
        base_ms: f64,
        category: AnimationCategory,
        window: Option<&WindowContext>,
    ) {
        let dur = service.duration_ms(base_ms, category);
        self.start(
            key,
            Track::new(range.0, range.1, dur, Ease::CubicOut),
            window,
        );
    }

    /// Glides an element from `from` offset to `0.0` (`AnimationHelper.Glide`).
    pub fn glide<M: SystemMotion>(
        &mut self,
        service: &AnimationService<M>,
        key: u64,
        from: f64,
        base_ms: f64,
        category: AnimationCategory,
        window: Option<&WindowContext>,
    ) {
        if from == 0.0 {
            self.set_immediate(key, 0.0, window);
            return;
        }
        let dur = service.duration_ms(base_ms, category);
        self.start(key, Track::new(from, 0.0, dur, Ease::CubicOut), window);
    }

    /// Shifts an element smoothly from its current offset to `to` (`AnimationHelper.Shift`).
    pub fn shift<M: SystemMotion>(
        &mut self,
        service: &AnimationService<M>,
        key: u64,
        to: f64,
        base_ms: f64,
        category: AnimationCategory,
        window: Option<&WindowContext>,
    ) {
        let current = self.value(key, 0.0);
        if (current - to).abs() < 1e-6 && !self.tracks.contains_key(&key) {
            return;
        }
        let dur = service.duration_ms(base_ms, category);
        self.start(key, Track::new(current, to, dur, Ease::CubicOut), window);
    }

    /// Popup open animation (`AnimationHelper.PopupOpen`: scale `0.14 -> 1.0`
    /// with `BackOut(0.18)` over 280 ms, opacity `0 -> 1` over 2/5 duration).
    pub fn popup_open<M: SystemMotion>(
        &mut self,
        service: &AnimationService<M>,
        scale_key: u64,
        opacity_key: u64,
        window: Option<&WindowContext>,
        on_completed: Option<Box<dyn FnOnce()>>,
    ) {
        let dur = service.duration_ms(280.0, AnimationCategory::FolderOpenClose);
        let mut scale_track = Track::new(
            POPUP_START_SCALE,
            1.0,
            dur,
            Ease::BackOut { amplitude: 0.18 },
        );
        if let Some(cb) = on_completed {
            scale_track = scale_track.with_on_completed(cb);
        }
        let fade_track = Track::new(0.0, 1.0, dur * 0.4, Ease::Linear);
        self.start(opacity_key, fade_track, window);
        self.start(scale_key, scale_track, window);
    }

    /// Popup close animation (`AnimationHelper.PopupClose`: scale `1.0 -> 0.14`
    /// with `CubicIn` over 170 ms, opacity `1 -> 0` over 2/3 duration after 1/3 delay).
    pub fn popup_close<M: SystemMotion>(
        &mut self,
        service: &AnimationService<M>,
        scale_key: u64,
        opacity_key: u64,
        window: Option<&WindowContext>,
        on_completed: Option<Box<dyn FnOnce()>>,
    ) {
        let dur = service.duration_ms(170.0, AnimationCategory::FolderOpenClose);
        let mut scale_track = Track::new(1.0, POPUP_START_SCALE, dur, Ease::CubicIn);
        if let Some(cb) = on_completed {
            scale_track = scale_track.with_on_completed(cb);
        }
        let fade_track =
            Track::new(1.0, 0.0, dur * (2.0 / 3.0), Ease::Linear).with_delay(dur / 3.0);
        self.start(opacity_key, fade_track, window);
        self.start(scale_key, scale_track, window);
    }

    /// Page slide + fade in (`AnimationHelper.PageIn`: `direction * 36 -> 0` over 200 ms).
    pub fn page_in<M: SystemMotion>(
        &mut self,
        service: &AnimationService<M>,
        offset_key: u64,
        opacity_key: u64,
        direction: i32,
        window: Option<&WindowContext>,
    ) {
        if direction == 0 {
            self.set_immediate(offset_key, 0.0, window);
            self.set_immediate(opacity_key, 1.0, window);
            return;
        }
        let dur = service.duration_ms(200.0, AnimationCategory::PageTransition);
        self.start(
            offset_key,
            Track::new(direction as f64 * 36.0, 0.0, dur, Ease::CubicOut),
            window,
        );
        self.start(
            opacity_key,
            Track::new(0.0, 1.0, dur, Ease::CubicOut),
            window,
        );
    }

    /// One-shot shimmer gloss pulse (`AnimationHelper.Shimmer`: `1.0 -> 0.8 -> 1.0` over 400 ms).
    pub fn shimmer<M: SystemMotion>(
        &mut self,
        service: &AnimationService<M>,
        opacity_key: u64,
        window: Option<&WindowContext>,
    ) {
        if !service.should_animate(AnimationCategory::Shimmer) {
            self.set_immediate(opacity_key, 1.0, window);
            return;
        }
        let dur = service.duration_ms(400.0, AnimationCategory::Shimmer);
        self.start(
            opacity_key,
            Track::new(1.0, 0.8, dur, Ease::SineInOut).with_auto_reverse(true),
            window,
        );
    }

    /// Whether `key` is the only track still running.
    pub fn runs_only(&self, key: u64) -> bool {
        self.tracks.len() == 1 && self.tracks.contains_key(&key)
    }

    /// [`Animator::tick`] by the time that really passed since the last frame.
    /// Windows often delivers the 16 ms timer late, so counting timer messages
    /// would play every animation in slow motion.
    pub fn tick_frame(&mut self, window: Option<&WindowContext>) -> bool {
        let now = Instant::now();
        let elapsed = self
            .last_frame
            .replace(now)
            .map_or(0.0, |last| now.duration_since(last).as_secs_f64() * 1000.0);
        self.tick(elapsed.clamp(f64::from(ANIM_TICK_MS), MAX_FRAME_MS), window)
    }

    /// Advances all active tracks by `dt_ms`, runs any completion callbacks,
    /// stops the timer when idle, and returns `true` if anything updated.
    pub fn tick(&mut self, dt_ms: f64, window: Option<&WindowContext>) -> bool {
        if self.tracks.is_empty() {
            self.sync_timer(window);
            return false;
        }
        let mut finished_keys = Vec::new();
        for (&key, track) in &mut self.tracks {
            let done = track.advance(dt_ms);
            self.values.insert(key, track.value());
            if done {
                finished_keys.push(key);
            }
        }
        let mut callbacks = Vec::new();
        for key in finished_keys {
            if let Some(mut track) = self.tracks.remove(&key)
                && let Some(cb) = track.take_completed()
            {
                callbacks.push(cb);
            }
        }
        self.sync_timer(window);
        for cb in callbacks {
            cb();
        }
        true
    }

    fn sync_timer(&mut self, window: Option<&WindowContext>) {
        let should_run = !self.tracks.is_empty();
        if should_run && !self.timer_running {
            self.timer_running = true;
            // The first frame moves on by one tick however long the window took to
            // get ready, so a popup does not appear already part-way through.
            self.last_frame = None;
            if let Some(win) = window {
                win.set_timer(ANIM_TIMER_ID, FRAME_TIMER_MS);
            }
        } else if !should_run && self.timer_running {
            self.timer_running = false;
            if let Some(win) = window {
                win.kill_timer(ANIM_TIMER_ID);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::rc::Rc;

    use super::*;

    #[derive(Clone)]
    struct FakeMotion(Rc<Cell<bool>>);

    impl FakeMotion {
        fn new(enabled: bool) -> Self {
            Self(Rc::new(Cell::new(enabled)))
        }
    }

    impl SystemMotion for FakeMotion {
        fn client_area_animation(&self) -> bool {
            self.0.get()
        }
    }

    #[test]
    fn animation_service_honors_global_category_follow_windows_and_speed_multiplier() {
        let motion = FakeMotion::new(true);
        let mut service = AnimationService::with_system(motion.clone());

        assert!(service.should_animate(AnimationCategory::FolderOpenClose));
        assert!(
            (service.duration_ms(200.0, AnimationCategory::FolderOpenClose) - 200.0).abs() < 1e-6
        );

        // Speed multiplier 2x halves duration; clamped to [0.25, 3.0] with 10 ms floor.
        service.set_settings(AnimationSettings {
            speed_multiplier: 2.0,
            ..Default::default()
        });
        assert!(
            (service.duration_ms(200.0, AnimationCategory::PageTransition) - 100.0).abs() < 1e-6
        );
        assert!((service.duration_ms(12.0, AnimationCategory::PageTransition) - 10.0).abs() < 1e-6);

        service.set_settings(AnimationSettings {
            speed_multiplier: 10.0, // clamped to 3.0
            ..Default::default()
        });
        assert!(
            (service.duration_ms(300.0, AnimationCategory::PageTransition) - 100.0).abs() < 1e-6
        );

        // Category toggle disables only that category.
        service.set_settings(AnimationSettings {
            tile_hover: false,
            ..Default::default()
        });
        assert!(!service.should_animate(AnimationCategory::TileHover));
        assert_eq!(
            service.duration_ms(150.0, AnimationCategory::TileHover),
            0.0
        );
        assert!(service.should_animate(AnimationCategory::PageTransition));

        // Follow Windows disables animations when Windows turns them off.
        motion.0.set(false);
        assert!(!service.should_animate(AnimationCategory::PageTransition));
        service.set_settings(AnimationSettings {
            follow_windows: false,
            ..Default::default()
        });
        assert!(service.should_animate(AnimationCategory::PageTransition));

        // Global off disables everything.
        service.set_settings(AnimationSettings {
            global_enabled: false,
            follow_windows: false,
            ..Default::default()
        });
        assert!(!service.should_animate(AnimationCategory::PageTransition));
    }

    #[test]
    fn easing_curves_and_animator_tracks_step_complete_and_stop_timer() {
        // CubicOut starts at 0, accelerates fast (0.875 at t=0.5), ends at 1.
        assert_eq!(Ease::CubicOut.sample(0.0), 0.0);
        assert!((Ease::CubicOut.sample(0.5) - 0.875).abs() < 1e-9);
        assert_eq!(Ease::CubicOut.sample(1.0), 1.0);

        // BackOut overshoots slightly past 1.0 before settling at 1.0.
        let back = Ease::BackOut { amplitude: 0.18 };
        assert!(back.sample(0.75) > 1.0);
        assert_eq!(back.sample(1.0), 1.0);

        let service = AnimationService::with_system(FakeMotion::new(true));
        let mut anim = Animator::new();
        let completed = Rc::new(Cell::new(0usize));
        let c = completed.clone();

        anim.popup_open(
            &service,
            1,
            2,
            None,
            Some(Box::new(move || c.set(c.get() + 1))),
        );
        assert!(anim.is_active());
        assert!(anim.timer_running());
        assert!((anim.value(1, 0.0) - POPUP_START_SCALE).abs() < 1e-6);

        // Mid-animation step.
        assert!(anim.tick(140.0, None));
        assert!(anim.value(1, 0.0) > 0.7);
        assert!((anim.value(2, 0.0) - 1.0).abs() < 1e-6); // fade finished at 112 ms
        assert_eq!(completed.get(), 0);

        // Finish animation -> callback runs and timer stops.
        assert!(anim.tick(150.0, None));
        assert!((anim.value(1, 0.0) - 1.0).abs() < 1e-6);
        assert_eq!(completed.get(), 1);
        assert!(!anim.is_active());
        assert!(!anim.timer_running());

        // When animations are disabled, popup_open snaps immediately without starting timer.
        let mut disabled = AnimationService::with_system(FakeMotion::new(false));
        disabled.set_settings(AnimationSettings {
            follow_windows: true,
            ..Default::default()
        });
        let c2 = completed.clone();
        anim.popup_open(
            &disabled,
            1,
            2,
            None,
            Some(Box::new(move || c2.set(c2.get() + 1))),
        );
        assert!(!anim.is_active());
        assert!(!anim.timer_running());
        assert_eq!(anim.value(1, 0.0), 1.0);
        assert_eq!(anim.value(2, 0.0), 1.0);
        assert_eq!(completed.get(), 2);
    }

    #[test]
    fn a_late_frame_moves_an_animation_on_by_the_time_that_passed() {
        let mut anim = Animator::new();
        anim.start(1, Track::new(0.0, 1000.0, 1000.0, Ease::Linear), None);
        assert!(anim.runs_only(1));
        std::thread::sleep(std::time::Duration::from_millis(30));
        anim.tick_frame(None);
        let first = anim.value(1, 0.0);
        assert!(
            (15.9..=16.1).contains(&first),
            "first frame is one tick: {first}"
        );
        std::thread::sleep(std::time::Duration::from_millis(25));
        anim.tick_frame(None);
        let late = anim.value(1, 0.0) - first;
        assert!((24.9..=33.1).contains(&late), "{late}");
        std::thread::sleep(std::time::Duration::from_millis(100));
        anim.tick_frame(None);
        let stalled = anim.value(1, 0.0) - first - late;
        assert!(
            (32.9..=33.1).contains(&stalled),
            "a stall moves it on by at most 33 ms: {stalled}"
        );
        anim.start(2, Track::new(0.0, 1.0, 100.0, Ease::Linear), None);
        assert!(!anim.runs_only(1));
    }

    #[test]
    fn shimmer_auto_reverses_and_shift_retargets_smoothly() {
        let service = AnimationService::with_system(FakeMotion::new(true));
        let mut anim = Animator::new();
        anim.shimmer(&service, 10, None);
        assert!(anim.tick(400.0, None));
        assert!((anim.value(10, 1.0) - 0.8).abs() < 1e-6);
        assert!(anim.tick(400.0, None));
        assert!((anim.value(10, 0.0) - 1.0).abs() < 1e-6);
        assert!(!anim.is_active());

        anim.shift(
            &service,
            20,
            100.0,
            200.0,
            AnimationCategory::DragGhost,
            None,
        );
        anim.tick(100.0, None);
        let mid = anim.value(20, 0.0);
        assert!((mid - 87.5).abs() < 1e-6);
        // Retarget from current mid value back to 0.
        anim.shift(&service, 20, 0.0, 200.0, AnimationCategory::DragGhost, None);
        assert!((anim.value(20, 0.0) - mid).abs() < 1e-6);
        anim.tick(200.0, None);
        assert!((anim.value(20, 1.0) - 0.0).abs() < 1e-6);
    }
}
