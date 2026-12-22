//! Easing curves and rectangle tweens for animations.

use std::time::{Duration, Instant};

use crate::frame::Rect;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Easing {
    Linear,
    /// CSS-style cubic bezier with control points (x1, y1), (x2, y2).
    Bezier(f32, f32, f32, f32),
}

impl Easing {
    pub fn parse(s: &str) -> Result<Easing, String> {
        let s = s.trim().to_ascii_lowercase();
        Ok(match s.as_str() {
            "linear" | "none" => Easing::Linear,
            "ease" => Easing::Bezier(0.25, 0.1, 0.25, 1.0),
            "ease-in" => Easing::Bezier(0.42, 0.0, 1.0, 1.0),
            "ease-out" => Easing::Bezier(0.0, 0.0, 0.2, 1.0),
            "ease-in-out" => Easing::Bezier(0.42, 0.0, 0.58, 1.0),
            "ease-out-back" | "overshoot" => Easing::Bezier(0.34, 1.56, 0.64, 1.0),
            _ => {
                let inner = s
                    .strip_prefix("cubic-bezier(")
                    .and_then(|r| r.strip_suffix(')'))
                    .ok_or_else(|| format!("unknown easing `{s}` (linear, ease, ease-in, ease-out, ease-in-out, ease-out-back, cubic-bezier(x1, y1, x2, y2))"))?;
                let v: Vec<f32> = inner.split(',').map(|x| x.trim().parse::<f32>()).collect::<Result<_, _>>().map_err(|_| format!("`{s}` needs four numbers"))?;
                if v.len() != 4 {
                    return Err(format!("`{s}` needs four numbers"));
                }
                if !(0.0..=1.0).contains(&v[0]) || !(0.0..=1.0).contains(&v[2]) {
                    return Err(format!("`{s}`: x1 and x2 must be between 0 and 1"));
                }
                Easing::Bezier(v[0], v[1], v[2], v[3])
            }
        })
    }

    /// Map linear progress `t` in [0, 1] to eased progress.
    pub fn apply(self, t: f32) -> f32 {
        let t = t.clamp(0.0, 1.0);
        match self {
            Easing::Linear => t,
            Easing::Bezier(x1, y1, x2, y2) => {
                // Solve x(u) = t for u with Newton's method, then return y(u).
                let bez = |a: f32, b: f32, u: f32| {
                    let v = 1.0 - u;
                    3.0 * v * v * u * a + 3.0 * v * u * u * b + u * u * u
                };
                let dbez = |a: f32, b: f32, u: f32| {
                    let v = 1.0 - u;
                    3.0 * v * v * a + 6.0 * v * u * (b - a) + 3.0 * u * u * (1.0 - b)
                };
                let mut u = t;
                for _ in 0..8 {
                    let x = bez(x1, x2, u) - t;
                    let d = dbez(x1, x2, u);
                    if x.abs() < 1e-5 || d.abs() < 1e-6 {
                        break;
                    }
                    u = (u - x / d).clamp(0.0, 1.0);
                }
                bez(y1, y2, u)
            }
        }
    }
}

/// Linear interpolation between rectangles at eased progress `t`.
pub fn lerp_rect(a: Rect, b: Rect, t: f32) -> Rect {
    let l = |x: u16, y: u16| (x as f32 + (y as f32 - x as f32) * t).round().max(0.0) as u16;
    Rect::new(l(a.x, b.x), l(a.y, b.y), l(a.w, b.w), l(a.h, b.h))
}

/// A running tween.
#[derive(Clone, Copy, Debug)]
pub struct Tween {
    pub start: Instant,
    pub duration: Duration,
    pub easing: Easing,
}

impl Tween {
    pub fn new(start: Instant, duration: Duration, easing: Easing) -> Tween {
        Tween { start, duration, easing }
    }
    /// Eased progress in [0, 1] (may overshoot for back easings).
    pub fn progress(&self, now: Instant) -> f32 {
        if self.duration.is_zero() {
            return 1.0;
        }
        let t = now.saturating_duration_since(self.start).as_secs_f32() / self.duration.as_secs_f32();
        self.easing.apply(t)
    }
    pub fn done(&self, now: Instant) -> bool {
        now >= self.start + self.duration
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn easings_hit_endpoints() {
        for name in ["linear", "ease", "ease-in", "ease-out", "ease-in-out", "cubic-bezier(0.2, 0.9, 0.1, 1)"] {
            let e = Easing::parse(name).unwrap();
            assert!((e.apply(0.0)).abs() < 1e-3, "{name}");
            assert!((e.apply(1.0) - 1.0).abs() < 1e-3, "{name}");
        }
        let out = Easing::parse("ease-out").unwrap();
        assert!(out.apply(0.5) > 0.5, "ease-out is ahead at the midpoint");
        let inn = Easing::parse("ease-in").unwrap();
        assert!(inn.apply(0.5) < 0.5);
    }

    #[test]
    fn bad_easings_are_errors() {
        assert!(Easing::parse("bouncy").is_err());
        assert!(Easing::parse("cubic-bezier(1, 2)").is_err());
        assert!(Easing::parse("cubic-bezier(2, 0, 0, 1)").is_err());
    }

    #[test]
    fn rect_lerp() {
        let a = Rect::new(0, 0, 10, 10);
        let b = Rect::new(10, 20, 30, 10);
        assert_eq!(lerp_rect(a, b, 0.0), a);
        assert_eq!(lerp_rect(a, b, 1.0), b);
        assert_eq!(lerp_rect(a, b, 0.5), Rect::new(5, 10, 20, 10));
    }
}
