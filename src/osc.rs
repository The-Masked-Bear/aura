//! Zero-dependency OSC 1.0 UDP head-tracking listener (`yaw`, `pitch`, `roll`).
//!
//! Accepts standard head-tracker packets on `/head/pose`, `/aura/listener/ypr`, or
//! `/tracking/euler` (`fff` degrees) as well as `/quaternion` (`ffff` w, x, y, z).

use std::net::UdpSocket;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Mutex,
};
use std::thread::{self, JoinHandle};

#[derive(Debug, Clone, Copy, Default)]
pub struct HeadPose {
    pub yaw_deg: f64,
    pub pitch_deg: f64,
    pub roll_deg: f64,
}

impl HeadPose {
    pub fn parse_str(s: &str) -> Result<Self, String> {
        let parts: Vec<&str> = s.split(',').collect();
        if parts.len() != 3 {
            return Err("expected --head-pose yaw,pitch,roll (e.g. 45,0,0)".into());
        }
        let yaw_deg: f64 = parts[0].trim().parse().map_err(|_| "invalid yaw")?;
        let pitch_deg: f64 = parts[1].trim().parse().map_err(|_| "invalid pitch")?;
        let roll_deg: f64 = parts[2].trim().parse().map_err(|_| "invalid roll")?;
        if !yaw_deg.is_finite() || !pitch_deg.is_finite() || !roll_deg.is_finite() {
            return Err("head pose angles must be finite numbers".into());
        }
        Ok(Self {
            yaw_deg,
            pitch_deg,
            roll_deg,
        })
    }
}

fn read_padded_cstr(data: &[u8], pos: &mut usize) -> Option<String> {
    let start = *pos;
    if start >= data.len() {
        return None;
    }
    let nul = data[start..].iter().position(|&b| b == 0)?;
    let s = std::str::from_utf8(&data[start..start + nul])
        .ok()?
        .to_string();
    *pos = start.checked_add((nul + 4) & !3)?;
    if *pos <= data.len() {
        Some(s)
    } else {
        None
    }
}

fn read_f32_be(data: &[u8], pos: &mut usize) -> Option<f32> {
    let end = pos.checked_add(4)?;
    if end > data.len() {
        return None;
    }
    let v = f32::from_be_bytes([data[*pos], data[*pos + 1], data[*pos + 2], data[*pos + 3]]);
    *pos = end;
    if v.is_finite() {
        Some(v)
    } else {
        None
    }
}

/// Parse one OSC 1.0 UDP message into a `HeadPose` if it matches a supported orientation path.
pub fn parse_osc_head_pose(packet: &[u8]) -> Option<HeadPose> {
    let mut pos = 0usize;
    let addr = read_padded_cstr(packet, &mut pos)?;
    let tags = read_padded_cstr(packet, &mut pos)?;
    let typetags = tags.strip_prefix(',')?;

    if matches!(
        addr.as_str(),
        "/head/pose" | "/aura/listener/ypr" | "/tracking/euler"
    ) && typetags.starts_with("fff")
    {
        let yaw = read_f32_be(packet, &mut pos)? as f64;
        let pitch = read_f32_be(packet, &mut pos)? as f64;
        let roll = read_f32_be(packet, &mut pos)? as f64;
        return Some(HeadPose {
            yaw_deg: yaw,
            pitch_deg: pitch,
            roll_deg: roll,
        });
    }
    if addr == "/quaternion" && typetags.starts_with("ffff") {
        let mut w = read_f32_be(packet, &mut pos)? as f64;
        let mut x = read_f32_be(packet, &mut pos)? as f64;
        let mut y = read_f32_be(packet, &mut pos)? as f64;
        let mut z = read_f32_be(packet, &mut pos)? as f64;
        let norm_sq = w * w + x * x + y * y + z * z;
        if !norm_sq.is_finite() || norm_sq < 1e-12 {
            return None;
        }
        let inv_norm = norm_sq.sqrt().recip();
        w *= inv_norm;
        x *= inv_norm;
        y *= inv_norm;
        z *= inv_norm;
        // Convert unit quaternion to intrinsic Z (yaw) -> X (pitch) -> Y (roll) Euler angles
        // matching spatial.rs (+X right, +Y front, +Z up).
        let r01 = 2.0 * (x * y - w * z);
        let r11 = 1.0 - 2.0 * (x * x + z * z);
        let r20 = 2.0 * (x * z - w * y);
        let r21 = 2.0 * (y * z + w * x);
        let r22 = 1.0 - 2.0 * (x * x + y * y);
        let sinp = r21.clamp(-1.0, 1.0);
        let pitch = sinp.asin().to_degrees();
        let (yaw, roll) = if sinp.abs() < 0.999_999 {
            (
                (-r01).atan2(r11).to_degrees(),
                (-r20).atan2(r22).to_degrees(),
            )
        } else {
            let r10 = 2.0 * (x * y + w * z);
            let r00 = 1.0 - 2.0 * (y * y + z * z);
            (r10.atan2(r00).to_degrees(), 0.0)
        };
        if yaw.is_finite() && pitch.is_finite() && roll.is_finite() {
            return Some(HeadPose {
                yaw_deg: yaw,
                pitch_deg: pitch,
                roll_deg: roll,
            });
        }
    }
    None
}

/// Live background OSC head-tracker handle.
pub struct OscTracker {
    pub pose: Arc<Mutex<HeadPose>>,
    local_addr: Option<std::net::SocketAddr>,
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl OscTracker {
    pub fn spawn(bind_addr: &str) -> Result<Self, String> {
        let socket = UdpSocket::bind(bind_addr)
            .map_err(|e| format!("failed to bind OSC {bind_addr}: {e}"))?;
        let local_addr = socket.local_addr().ok();
        let _ = socket.set_read_timeout(Some(std::time::Duration::from_millis(50)));
        let pose = Arc::new(Mutex::new(HeadPose::default()));
        let stop = Arc::new(AtomicBool::new(false));
        let p_clone = Arc::clone(&pose);
        let s_clone = Arc::clone(&stop);
        let handle = thread::spawn(move || {
            let mut buf = [0u8; 512];
            while !s_clone.load(Ordering::Relaxed) {
                if let Ok((n, _)) = socket.recv_from(&mut buf) {
                    if let Some(hp) = parse_osc_head_pose(&buf[..n]) {
                        if let Ok(mut guard) = p_clone.lock() {
                            *guard = hp;
                        }
                    }
                }
            }
        });
        Ok(Self {
            pose,
            local_addr,
            stop,
            handle: Some(handle),
        })
    }

    pub fn local_addr(&self) -> Option<std::net::SocketAddr> {
        self.local_addr
    }

    pub fn current(&self) -> HeadPose {
        self.pose.lock().map(|g| *g).unwrap_or_default()
    }
}

impl Drop for OscTracker {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn osc_euler_packet_parses_cleanly() {
        let mut pkt = Vec::new();
        pkt.extend_from_slice(b"/aura/listener/ypr\0\0"); // 20 bytes (aligned to 4)
        pkt.extend_from_slice(b",fff\0\0\0\0"); // 8 bytes
        pkt.extend_from_slice(&42.5f32.to_be_bytes());
        pkt.extend_from_slice(&(-12.0f32).to_be_bytes());
        pkt.extend_from_slice(&3.0f32.to_be_bytes());
        let hp = parse_osc_head_pose(&pkt).unwrap();
        assert!((hp.yaw_deg - 42.5).abs() < 1e-4);
        assert!((hp.pitch_deg + 12.0).abs() < 1e-4);
        assert!((hp.roll_deg - 3.0).abs() < 1e-4);
    }

    #[test]
    fn osc_quaternion_axes_and_validation() {
        let mk_quat = |w: f32, x: f32, y: f32, z: f32| {
            let mut pkt = Vec::new();
            pkt.extend_from_slice(b"/quaternion\0"); // 12 bytes
            pkt.extend_from_slice(b",ffff\0\0\0"); // 8 bytes
            for v in [w, x, y, z] {
                pkt.extend_from_slice(&v.to_be_bytes());
            }
            pkt
        };
        // Reject zero-norm and NaN quaternions
        assert!(parse_osc_head_pose(&mk_quat(0.0, 0.0, 0.0, 0.0)).is_none());
        assert!(parse_osc_head_pose(&mk_quat(f32::NAN, 0.0, 0.0, 0.0)).is_none());
        assert!(HeadPose::parse_str("NaN,0,0").is_err());
        assert!(HeadPose::parse_str("0,inf,0").is_err());

        // Non-unit +90 deg Z-rotation (yaw) should normalize cleanly
        let s = (std::f32::consts::FRAC_PI_4).sin();
        let c = (std::f32::consts::FRAC_PI_4).cos();
        let hp = parse_osc_head_pose(&mk_quat(2.0 * c, 0.0, 0.0, 2.0 * s)).unwrap();
        assert!((hp.yaw_deg.abs() - 90.0).abs() < 1e-3, "yaw={}", hp.yaw_deg);
        assert!(hp.pitch_deg.abs() < 1e-3, "pitch={}", hp.pitch_deg);
        assert!(hp.roll_deg.abs() < 1e-3, "roll={}", hp.roll_deg);
    }
}
