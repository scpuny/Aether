//! Host network interface byte counters and rate sampling.
//!
//! Aggregates cumulative received/transmitted bytes of physical network
//! interfaces, excluding loopback and virtual/tunnel devices to avoid double
//! counting. Sampling is performed on demand by the engine's 500ms ticker.

use std::io;
use std::time::Instant;
use tracing::debug;

#[derive(Debug, Clone, Copy, Default)]
pub struct NetRate {
    pub rx_bps: u64,
    pub tx_bps: u64,
}

pub struct NetMonitor {
    last: Option<(Instant, (u64, u64))>,
}

impl Default for NetMonitor {
    fn default() -> Self {
        Self::new()
    }
}

impl NetMonitor {
    pub fn new() -> Self {
        Self { last: None }
    }

    /// Compute instantaneous aggregate bytes/sec from the previous sample.
    /// The first sample establishes a baseline and returns zero.
    pub fn sample(&mut self) -> NetRate {
        let totals = match read_interface_totals() {
            Ok(v) => v,
            Err(e) => {
                debug!("failed to read host network counters: {e}");
                return NetRate::default();
            }
        };
        let now = Instant::now();
        let rate = match self.last {
            Some((prev_at, (prev_rx, prev_tx))) => {
                let dt = now.duration_since(prev_at).as_secs_f64();
                if dt > 0.0 {
                    let rx = totals.0.saturating_sub(prev_rx);
                    let tx = totals.1.saturating_sub(prev_tx);
                    NetRate {
                        rx_bps: (rx as f64 / dt) as u64,
                        tx_bps: (tx as f64 / dt) as u64,
                    }
                } else {
                    NetRate::default()
                }
            }
            None => NetRate::default(),
        };
        self.last = Some((now, totals));
        rate
    }
}

#[cfg(target_os = "macos")]
fn read_interface_totals() -> io::Result<(u64, u64)> {
    let out = std::process::Command::new("netstat")
        .args(["-ib", "-n"])
        .output()?;
    if !out.status.success() {
        return Err(io::Error::other(format!(
            "netstat exited with {}",
            out.status
        )));
    }
    // Prefer the interface carrying the default route so virtual/tunnel
    // adapters are not double counted. Fall back to all physical interfaces.
    let default_if = std::process::Command::new("route")
        .args(["-n", "get", "default"])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .and_then(|o| {
            String::from_utf8_lossy(&o.stdout)
                .lines()
                .find_map(|l| l.trim().strip_prefix("interface:").map(str::trim))
                .map(str::to_string)
        });
    let text = String::from_utf8_lossy(&out.stdout);
    let mut rx = 0u64;
    let mut tx = 0u64;
    for line in text.lines().skip(1) {
        let f: Vec<&str> = line.split_whitespace().collect();
        // Only the <Link#N> row carries interface-wide counters; address rows
        // repeat the same counts per protocol family.
        if f.len() < 10 || !f[2].starts_with("<Link#") {
            continue;
        }
        let name = f[0].trim_end_matches('*');
        if !is_physical_interface(name) {
            continue;
        }
        if let Some(ref primary) = default_if {
            if name != primary {
                continue;
            }
        }
        rx = rx.saturating_add(f[6].parse::<u64>().unwrap_or(0));
        tx = tx.saturating_add(f[9].parse::<u64>().unwrap_or(0));
    }
    Ok((rx, tx))
}

#[cfg(target_os = "linux")]
fn read_interface_totals() -> io::Result<(u64, u64)> {
    let text = std::fs::read_to_string("/proc/net/dev")?;
    let mut rx = 0u64;
    let mut tx = 0u64;
    for line in text.lines().skip(2) {
        let Some((name, rest)) = line.split_once(':') else {
            continue;
        };
        let name = name.trim();
        if !is_physical_interface(name) {
            continue;
        }
        let f: Vec<&str> = rest.split_whitespace().collect();
        if f.len() < 9 {
            continue;
        }
        rx = rx.saturating_add(f[0].parse::<u64>().unwrap_or(0));
        tx = tx.saturating_add(f[8].parse::<u64>().unwrap_or(0));
    }
    Ok((rx, tx))
}

#[cfg(target_os = "windows")]
fn read_interface_totals() -> io::Result<(u64, u64)> {
    let script = "(Get-NetAdapter -Physical | Get-NetAdapterStatistics) | Select-Object Name,ReceivedBytes,SentBytes | ConvertTo-Json -Compress";
    let out = std::process::Command::new("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command", script])
        .output()?;
    if !out.status.success() {
        return Err(io::Error::other(format!(
            "powershell exited with {}",
            out.status
        )));
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Ok((0, 0));
    }
    let entries: serde_json::Value = serde_json::from_str(trimmed)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    let list = match entries {
        serde_json::Value::Array(v) => v,
        serde_json::Value::Object(_) => vec![entries],
        _ => return Ok((0, 0)),
    };
    let mut rx = 0u64;
    let mut tx = 0u64;
    for item in list {
        let name = item.get("Name").and_then(|v| v.as_str()).unwrap_or("");
        if !is_physical_interface(name) {
            continue;
        }
        rx = rx.saturating_add(item.get("ReceivedBytes").and_then(|v| v.as_u64()).unwrap_or(0));
        tx = tx.saturating_add(item.get("SentBytes").and_then(|v| v.as_u64()).unwrap_or(0));
    }
    Ok((rx, tx))
}

#[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
fn read_interface_totals() -> io::Result<(u64, u64)> {
    Ok((0, 0))
}

fn is_physical_interface(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    let is_loopback_or_virtual = lower.starts_with("lo")
        || lower.starts_with("utun")
        || lower.starts_with("gif")
        || lower.starts_with("stf")
        || lower.starts_with("awdl")
        || lower.starts_with("llw")
        || lower.starts_with("ap")
        || lower.starts_with("bridge")
        || lower.starts_with("veth")
        || lower.starts_with("docker")
        || lower.starts_with("virbr")
        || lower.starts_with("tun")
        || lower.starts_with("tap")
        || lower.starts_with("ppp")
        || lower.contains("loopback")
        || lower.contains("virtual");
    if is_loopback_or_virtual {
        return false;
    }
    let is_physical = lower.starts_with("en")
        || lower.starts_with("eth")
        || lower.starts_with("wlan")
        || lower.starts_with("wlp")
        || lower.starts_with("wl")
        || lower.starts_with("ethernet")
        || lower.starts_with("wi-fi")
        || lower.starts_with("local area");
    is_physical && lower.chars().next().map(|c| c.is_ascii_alphabetic()).unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn excludes_loopback_and_virtual_interfaces() {
        for name in ["en0", "en1", "eth0", "wlan0", "Ethernet", "Wi-Fi"] {
            assert!(is_physical_interface(name), "expected physical: {name}");
        }
        for name in [
            "lo0", "utun3", "awdl0", "llw0", "bridge0", "veth12", "docker0", "virbr0",
            "Ethernet Virtual Adapter", "ppp0",
        ] {
            assert!(!is_physical_interface(name), "expected virtual: {name}");
        }
    }

    #[test]
    fn first_sample_establishes_baseline() {
        let mut monitor = NetMonitor::new();
        let rate = monitor.sample();
        assert_eq!(rate.rx_bps, 0);
        assert_eq!(rate.tx_bps, 0);
    }
}
