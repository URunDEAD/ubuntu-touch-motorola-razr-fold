//! Tells when the phone is laid on its face, and when it is picked up again.

/// Thousandths of the earth's gravity, along the axis out of the display.
const DOWN: f32 = -850.0;
const UP: f32 = -400.0;
/// For so long, in seconds, before it counts.
const STILL: f64 = 0.8;

#[derive(Default)]
pub struct Detector {
    /// Not known until the first clear position.
    down: Option<bool>,
    /// The other position, and since when.
    changing: Option<f64>,
}

impl Detector {
    /// Takes the time in seconds and the acceleration out of the display. Gives the new position when it changes.
    pub fn take(&mut self, time: f64, z: f32) -> Option<bool> {
        let position = if z < DOWN {
            true
        } else if z > UP {
            false
        } else {
            self.changing = None;
            return None;
        };
        let Some(before) = self.down else {
            self.down = Some(position);
            return None;
        };
        if position == before {
            self.changing = None;
        } else if time - *self.changing.get_or_insert(time) >= STILL {
            self.changing = None;
            self.down = Some(position);
            return Some(position);
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn turns(z: impl Fn(f64) -> f32) -> Vec<bool> {
        let mut d = Detector::default();
        (0..1000).filter_map(|i| d.take(f64::from(i) / 100.0, z(f64::from(i) / 100.0))).collect()
    }

    #[test]
    fn down_and_up_again() {
        assert_eq!(turns(|t| if (2.0..6.0).contains(&t) { -1000.0 } else { 1000.0 }), [true, false]);
    }

    #[test]
    fn short_turns_and_the_first_position_do_not_count() {
        assert!(turns(|t| if (2.0..2.5).contains(&t) { -1000.0 } else { 1000.0 }).is_empty());
        assert!(turns(|_| -1000.0).is_empty());
        assert!(turns(|t| if t < 2.0 { 1000.0 } else { -600.0 }).is_empty(), "leaning");
    }
}
