/// Nearest-rank latency summary. Rank is `ceil(p/100 * n)`, then the sample at that
/// position in the sorted series (1-based).
#[derive(Debug, Clone, PartialEq)]
pub struct LatencyStats {
    pub n: usize,
    pub p50_ms: f64,
    pub p95_ms: f64,
    pub mean_ms: f64,
    pub max_ms: f64,
    pub min_ms: f64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatsError;

pub fn summarize(samples_ms: &[f64]) -> Result<LatencyStats, StatsError> {
    if samples_ms.is_empty() {
        return Err(StatsError);
    }
    let mut sorted = samples_ms.to_vec();
    sorted.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let n = sorted.len();
    let percentile = |p: f64| {
        let rank = (p / 100.0 * n as f64).ceil() as usize;
        let index = rank.saturating_sub(1).min(n - 1);
        sorted[index]
    };
    let sum: f64 = sorted.iter().copied().sum();
    Ok(LatencyStats {
        n,
        p50_ms: percentile(50.0),
        p95_ms: percentile(95.0),
        mean_ms: sum / n as f64,
        max_ms: sorted[n - 1],
        min_ms: sorted[0],
    })
}
