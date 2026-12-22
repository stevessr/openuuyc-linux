//! Controller pose offsets matching `pico-connect-linux/src/vr/controller_offset.rs`.
//!
//! Aligns PICO's reported tracking origin with the origin SteamVR / OpenVR
//! render models and bindings expect:
//!   `q_out = q_pico * Z(roll) * Y(yaw) * X(pitch)`
//!   `p_out = p_pico + rotate(q_out, t)`

#[allow(dead_code)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ControllerModel {
    Neo2,
    Neo3,
    Pico4,
    Pico4S,
}

#[allow(dead_code)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct PoseOffset {
    pub t: [f64; 3],
    pub pitch: f64,
    pub yaw: f64,
    pub roll: f64,
}

#[allow(dead_code)]
impl ControllerModel {
    pub(crate) fn from_device_name(name: &str) -> Self {
        if name.contains('2') {
            Self::Neo2
        } else if name.contains('3') {
            Self::Neo3
        } else if name.contains("4 Ultra") || name.contains("4 ultra") {
            Self::Pico4S
        } else if name.contains('4') {
            Self::Pico4
        } else {
            Self::Pico4S
        }
    }

    pub(crate) fn offset(self, left: bool) -> PoseOffset {
        let side = if left { -1.0 } else { 1.0 };
        match self {
            Self::Neo2 => PoseOffset {
                t: [0.0; 3],
                pitch: 0.0,
                yaw: 0.0,
                roll: 0.0,
            },
            Self::Neo3 => PoseOffset {
                t: [0.006 * side, 0.007, -0.077],
                pitch: 28.0,
                yaw: 0.0,
                roll: 0.0,
            },
            Self::Pico4 => PoseOffset {
                t: [0.002 * side, 0.007, -0.075],
                pitch: 33.0,
                yaw: 3.0 * side,
                roll: 0.0,
            },
            Self::Pico4S => PoseOffset {
                t: [0.002 * side, 0.007, -0.075],
                pitch: 30.0,
                yaw: 3.0 * side,
                roll: 0.0,
            },
        }
    }
}

type Quat = [f64; 4]; // w, x, y, z

fn mul(a: Quat, b: Quat) -> Quat {
    [
        a[0] * b[0] - a[1] * b[1] - a[2] * b[2] - a[3] * b[3],
        a[0] * b[1] + a[1] * b[0] + a[2] * b[3] - a[3] * b[2],
        a[0] * b[2] - a[1] * b[3] + a[2] * b[0] + a[3] * b[1],
        a[0] * b[3] + a[1] * b[2] - a[2] * b[1] + a[3] * b[0],
    ]
}

fn axis(i: usize, deg: f64) -> Quat {
    let h = deg.to_radians() / 2.0;
    let mut q = [h.cos(), 0.0, 0.0, 0.0];
    q[1 + i] = h.sin();
    q
}

fn rotate(q: Quat, v: [f64; 3]) -> [f64; 3] {
    let r = mul(mul(q, [0.0, v[0], v[1], v[2]]), [q[0], -q[1], -q[2], -q[3]]);
    [r[1], r[2], r[3]]
}

#[allow(dead_code)]
pub(crate) fn apply(off: &PoseOffset, pos: &mut [f32; 3], rot: &mut [f32; 4]) {
    let q_off = mul(mul(axis(2, off.roll), axis(1, off.yaw)), axis(0, off.pitch));
    let q = [rot[3], rot[0], rot[1], rot[2]].map(f64::from);
    let q = mul(q, q_off);
    let d = rotate(q, off.t);
    for i in 0..3 {
        pos[i] = (f64::from(pos[i]) + d[i]) as f32;
    }
    *rot = [q[1], q[2], q[3], q[0]].map(|c| c as f32);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_official_pico_4s_left_offset() {
        let mut pos = [0.0f32; 3];
        let mut rot = [0.0f32, 0.0, 0.0, 1.0];
        apply(&ControllerModel::Pico4S.offset(true), &mut pos, &mut rot);
        let close = |a: f32, b: f64| (f64::from(a) - b).abs() < 1e-5;
        assert!(
            close(pos[0], 0.00122) && close(pos[1], 0.04356) && close(pos[2], -0.06147),
            "{pos:?}"
        );
        assert!(
            close(rot[3], 0.96559)
                && close(rot[0], 0.25873)
                && close(rot[1], -0.02528)
                && close(rot[2], 0.00678),
            "{rot:?}"
        );
    }

    #[test]
    fn selects_model_from_headset_name() {
        assert_eq!(ControllerModel::from_device_name("swan"), ControllerModel::Pico4S);
        assert_eq!(
            ControllerModel::from_device_name("PICO 4 Ultra"),
            ControllerModel::Pico4S
        );
        assert_eq!(ControllerModel::from_device_name("PICO 4"), ControllerModel::Pico4);
        assert_eq!(
            ControllerModel::from_device_name("PICO Neo3 Link"),
            ControllerModel::Neo3
        );
        assert_eq!(
            ControllerModel::from_device_name("Pico Neo 2"),
            ControllerModel::Neo2
        );
    }
}
