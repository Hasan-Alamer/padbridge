//! How the controller is held, for the test of its motion: from the speed at which it turns, and
//! from the pull of the earth, which keeps that from drifting away.

use crate::report::{State, ACCEL_PER_G, GYRO_PER_DEGREE};

type Vector = [f32; 3];
/// Where the right side, the face and the lower edge of something point to.
pub type Turn = [Vector; 3];

const STRAIGHT: Turn = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
/// How far it must be tilted to count, as the sine of the angle: 25 degrees.
const FAR: f32 = 0.42;
/// How fast it must have been turned, in degrees a second. Shows that not only the pull is felt.
const FAST: f32 = 15.0;
/// Slower than this is noise.
const NOISE: f32 = 1.0;
/// How quickly the pull of the earth corrects the rest, a second.
const CORRECT: f32 = 2.0;

fn dot(a: Vector, b: Vector) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: Vector, b: Vector) -> Vector {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

fn unit(v: Vector) -> Option<Vector> {
    let length = dot(v, v).sqrt();
    (length > 1e-3).then(|| v.map(|x| x / length))
}

/// Turns a vector around an axis; the length of the axis is the angle in radians.
fn turned(v: Vector, axis: Vector) -> Vector {
    let angle = dot(axis, axis).sqrt();
    let Some(k) = unit(axis).filter(|_| angle > 1e-6) else { return v };
    let (sin, cos) = angle.sin_cos();
    let (side, along) = (cross(k, v), dot(k, v) * (1.0 - cos));
    [0, 1, 2].map(|i| v[i] * cos + side[i] * sin + k[i] * along)
}

/// Between how it was held and how it is held now, so that few reports a second look smooth.
pub fn between(from: Turn, to: Turn, part: f32) -> Turn {
    let mix = |i: usize| unit([0, 1, 2].map(|n| from[i][n] + (to[i][n] - from[i][n]) * part));
    let (Some(x), Some(y)) = (mix(0), mix(1)) else { return to };
    let Some(z) = unit(cross(x, y)) else { return to };
    [x, cross(z, x), z]
}

/// The controller while it is moved around.
#[derive(Clone, Debug, Default)]
pub struct Test {
    /// The room as the controller sees it: its right, up, and towards the player.
    room: Option<Turn>,
    /// The same when it was last straightened.
    start: Option<Turn>,
    /// Which ways it was tilted: up, down, left and right.
    pub reached: [bool; 4],
    /// The fastest turn so far, up or down, and to the sides.
    fastest: [f32; 2],
    /// The controller never told anything.
    pub silent: bool,
}

impl Test {
    pub fn report(&mut self, state: &State, seconds: f32) {
        self.silent = state.accel == [0; 3];
        let pull = unit(state.accel.map(|v| f32::from(v) / ACCEL_PER_G));
        let speed = state.gyro.map(|v| f32::from(v) / GYRO_PER_DEGREE).map(|v| if v.abs() < NOISE { 0.0 } else { v });
        let Some(up) = pull else { return };
        let mut room = self.room.unwrap_or_else(|| {
            // The controller points away from the player to begin with.
            let right = unit(cross(up, STRAIGHT[2])).unwrap_or(STRAIGHT[0]);
            [right, up, cross(right, up)]
        });
        // While the controller turns one way, the room turns the other way for it.
        let wrong = cross(up, room[1]);
        let turn = [0, 1, 2].map(|i| -(speed[i].to_radians() + wrong[i] * CORRECT) * seconds);
        room = room.map(|v| turned(v, turn));
        // Rounding would let them drift apart.
        let y = unit(room[1]).unwrap_or(up);
        let x = unit(cross(y, room[2])).unwrap_or(STRAIGHT[0]);
        room = [x, y, cross(x, y)];
        self.room = Some(room);
        self.start.get_or_insert(room);

        self.fastest = [self.fastest[0].max(speed[0].abs()), self.fastest[1].max(speed[2].abs())];
        let [right, _, near] = self.turn();
        for (i, far) in [-near[1], near[1], right[1], -right[1]].into_iter().enumerate() {
            self.reached[i] |= far > FAR && self.fastest[i / 2] > FAST;
        }
    }

    /// Where the parts of the controller point to, compared with how it was held when it was
    /// straightened: right, out of its face and towards the player.
    pub fn turn(&self) -> Turn {
        let (Some(now), Some(start)) = (self.room, self.start) else { return STRAIGHT };
        // A direction of the controller, seen from the room, and then from how it was held.
        STRAIGHT.map(|part| {
            let in_room = now.map(|axis| dot(axis, part));
            [0, 1, 2].map(|i| (0..3).map(|j| start[j][i] * in_room[j]).sum())
        })
    }

    /// How far it is tilted up, down, left and right now; 1 is enough.
    pub fn far(&self) -> [f32; 4] {
        let [right, _, near] = self.turn();
        [-near[1], near[1], right[1], -right[1]].map(|far| (far / FAR).clamp(0.0, 1.0))
    }

    pub fn straighten(&mut self) {
        self.start = self.room;
    }

    pub fn is_done(&self) -> bool {
        self.reached == [true; 4]
    }
}

/// For tests and made-up controllers: held like this, turned around these axes in degrees.
pub fn sample(moves: &[(usize, f32)]) -> (Test, State) {
    let mut test = Test::default();
    let mut up = [0.0, 0.8, 0.6];
    let mut state = State::default();
    let mut step = |up: Vector, speed: Vector| {
        state.accel = up.map(|v| (v * ACCEL_PER_G) as i16);
        state.gyro = speed.map(|v| (v * GYRO_PER_DEGREE) as i16);
        test.report(&state, 0.01);
    };
    (0..10).for_each(|_| step(up, [0.0; 3]));
    for &(axis, degrees) in moves {
        let mut speed = [0.0; 3];
        speed[axis] = degrees * 2.0;
        for _ in 0..50 {
            up = turned(up, speed.map(|v| -v.to_radians() * 0.01));
            step(up, speed);
        }
    }
    (test, state)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn near(a: Turn, b: Turn) -> bool {
        a.iter().flatten().zip(b.iter().flatten()).all(|(a, b)| (a - b).abs() < 0.05)
    }

    #[test]
    fn follows_the_controller() {
        let (sin, cos) = 40f32.to_radians().sin_cos();
        let after = |moves: &[(usize, f32)]| sample(moves).0;
        assert!(near(after(&[]).turn(), STRAIGHT));
        // The far edge goes up, so the near one goes down.
        assert!(near(after(&[(0, 40.0)]).turn(), [[1.0, 0.0, 0.0], [0.0, cos, sin], [0.0, -sin, cos]]), "{:?}", after(&[(0, 40.0)]).turn());
        assert_eq!(after(&[(0, 40.0)]).reached, [true, false, false, false]);
        assert_eq!(after(&[(0, -40.0)]).reached, [false, true, false, false]);
        // The right side goes up: that is tilted to the left.
        assert!(near(after(&[(2, 40.0)]).turn(), [[cos, sin, 0.0], [-sin, cos, 0.0], [0.0, 0.0, 1.0]]));
        assert_eq!(after(&[(2, 40.0)]).reached, [false, false, true, false]);
        // Turned to the left, flat like a wheel on a table. Then the right side points away.
        assert!(near(after(&[(1, 40.0)]).turn(), [[cos, 0.0, -sin], [0.0, 1.0, 0.0], [sin, 0.0, cos]]));
        assert_eq!(after(&[(1, 40.0)]).reached, [false; 4]);
        let all = after(&[(0, 40.0), (0, -80.0), (0, 40.0), (2, 40.0), (2, -80.0), (2, 40.0)]);
        assert!(all.is_done() && near(all.turn(), STRAIGHT), "{all:?}");
    }

    #[test]
    fn a_dead_or_missing_sensor_is_not_called_fine() {
        // Only the pull of the earth, as if the other sensor were broken.
        let mut test = Test::default();
        for i in 0..400 {
            let angle = (i as f32 * 0.02).sin();
            let accel = [angle.sin(), angle.cos(), 0.0].map(|v| (v * ACCEL_PER_G) as i16);
            test.report(&State { accel, ..Default::default() }, 0.01);
        }
        assert_eq!(test.reached, [false; 4]);
        test.report(&State::default(), 0.01);
        assert!(test.silent);
    }

    #[test]
    fn lying_still_it_stays_and_can_be_straightened() {
        let (mut test, mut state) = sample(&[(2, 40.0)]);
        // A little noise and a wrong zero, as real ones have.
        state.gyro = [12, -9, 14];
        let before = test.turn();
        (0..1000).for_each(|_| test.report(&state, 0.01));
        assert!(near(before, test.turn()), "{before:?} {:?}", test.turn());
        let half = between(STRAIGHT, before, 0.5);
        assert!((half[0][1] - 20f32.to_radians().sin()).abs() < 0.02 && near(between(half, before, 1.0), before), "{half:?}");
        let far = test.far();
        assert!(far[2] == 1.0 && far[3] == 0.0 && far[0] < 0.1);
        test.straighten();
        assert!(near(test.turn(), STRAIGHT));
    }
}
