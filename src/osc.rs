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
        Ok(Self {
            yaw_deg: parts[0].trim().parse().map_err(|_| "invalid yaw")?,
            pitch_deg: parts[1].trim().parse().map_err(|_| "invalid pitch")?,
            roll_deg: parts[2].trim().parse().map_err(|_| "invalid roll")?,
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
        let w = read_f32_be(packet, &mut pos)? as f64;
        let x = read_f32_be(packet, &mut pos)? as f64;
        let y = read_f32_be(packet, &mut pos)? as f64;
        let z = read_f32_be(packet, &mut pos)? as f64;
        // Convert quaternion to Tait-Bryan yaw/pitch/roll in degrees
        let sinp = 2.0 * (w * y - z * x);
        let pitch = if sinp.abs() >= 1.0 {
            sinp.signum() * 90.0
        } else {
            sinp.asin().to_degrees()
        };
        let yaw = (2.0 * (w * z + x * y))
            .atan2(1.0 - 2.0 * (y * y + z * z))
            .to_degrees();
        let roll = (2.0 * (w * x + y * z))
            .atan2(1.0 - 2.0 * (x * x + y * y))
            .to_degrees();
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
}
