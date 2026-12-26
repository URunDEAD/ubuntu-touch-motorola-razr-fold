//! Tells two quick chops from other movements.
//!
//! A chop swings the phone along its long side: strongly one way when it is stopped, then back. Two chops
//! are two such peaks shortly after each other. Walking, turning and putting the phone down give weaker ones.

/// Thousandths of the earth's gravity.
const PEAK: f32 = 3000.0;
const BACK: f32 = -2000.0;
/// Between the two peaks, in seconds.
const NEAR: f64 = 0.12;
const FAR: f64 = 0.45;
/// Nothing counts for so long after two chops, as the hand still swings.
const REST: f64 = 1.0;
/// How fast the resting position is learned, per sample at 100 per second.
const LEARN: f32 = 0.02;

#[derive(Default)]
pub struct Detector {
    rest: Option<f32>,
    first: Option<f64>,
    back: bool,
    quiet_until: f64,
}

impl Detector {
    /// Takes the time in seconds and the acceleration along the long side. True at the second chop.
    pub fn take(&mut self, time: f64, y: f32) -> bool {
        let rest = self.rest.get_or_insert(y);
        *rest += (y - *rest) * LEARN;
        let swing = y - *rest;
        if self.first.is_some_and(|t| time - t > FAR) {
            self.first = None;
        }
        if swing < BACK && self.first.is_some() {
            self.back = true;
        }
        if swing <= PEAK || time < self.quiet_until {
            return false;
        }
        match self.first {
            Some(t) if self.back && time - t >= NEAR => {
                *self = Detector { rest: self.rest, quiet_until: time + REST, ..Default::default() };
                return true;
            }
            Some(_) if !self.back => {}
            _ => {
                self.first = Some(time);
                self.back = false;
            }
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::TAU;

    fn count(movement: impl Fn(f64) -> f64) -> usize {
        let mut d = Detector::default();
        (0..600).filter(|&i| d.take(f64::from(i) / 100.0, movement(f64::from(i) / 100.0) as f32)).count()
    }
    fn swings(n: f64, strength: f64) -> impl Fn(f64) -> f64 {
        move |t| if (1.0..1.0 + n * 0.25).contains(&t) { strength * (TAU * 4.0 * (t - 1.0)).sin() } else { 0.0 }
    }

    #[test]
    fn two_chops_count_once() {
        assert_eq!(count(swings(2.0, 5000.0)), 1);
        assert_eq!(count(swings(4.0, 5000.0)), 1);
    }

    #[test]
    fn other_movements_do_not_count() {
        assert_eq!(count(swings(1.0, 6000.0)), 0, "one chop");
        assert_eq!(count(|t| 1500.0 * (TAU * 2.0 * t).sin()), 0, "walking");
        assert_eq!(count(|t| 1000.0 * t.sin()), 0, "turning");
        assert_eq!(count(|t| if (1.0..1.04).contains(&t) || (1.3..1.34).contains(&t) { 6000.0 } else { 0.0 }), 0, "knocks");
    }
}
