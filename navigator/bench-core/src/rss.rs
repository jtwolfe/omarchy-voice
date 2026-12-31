/// Resident set from `/proc/self/status`. `VmRSS` is current, `VmHWM` is the peak.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ResidentSet {
    pub current_bytes: u64,
    pub peak_bytes: u64,
}

pub fn parse_proc_status(text: &str) -> Option<ResidentSet> {
    let current = field_bytes(text, "VmRSS")?;
    let peak = field_bytes(text, "VmHWM")?;
    Some(ResidentSet {
        current_bytes: current,
        peak_bytes: peak,
    })
}

pub fn read_resident_set() -> Option<ResidentSet> {
    let text = std::fs::read_to_string("/proc/self/status").ok()?;
    parse_proc_status(&text)
}

fn field_bytes(text: &str, name: &str) -> Option<u64> {
    for line in text.lines() {
        let Some(rest) = line.strip_prefix(name) else {
            continue;
        };
        if !rest.starts_with(':') {
            continue;
        }
        let Some(number) = rest[1..].split_whitespace().next() else {
            continue;
        };
        let Ok(kib) = number.parse::<u64>() else {
            continue;
        };
        return Some(kib.saturating_mul(1024));
    }
    None
}
