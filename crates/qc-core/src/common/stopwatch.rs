//! 구간 계측기. 캡처 경로의 각 단계가 몇 ms인지 로그에 남기는 데 쓴다.
//!
//! 성능 예산(단축키→오버레이 100ms)을 지키고 있는지는 실측하지 않으면
//! 알 수 없다. 느려졌을 때 어디가 느려졌는지 바로 보이게 하려고 구간마다
//! 이름을 붙여 쌓아 둔다.

use std::time::Instant;

pub struct Stopwatch {
    start: Instant,
    last: Instant,
    laps: Vec<(&'static str, f64)>,
}

impl Stopwatch {
    pub fn new() -> Self {
        let now = Instant::now();
        Self { start: now, last: now, laps: Vec::new() }
    }

    /// 직전 구간에 이름을 붙여 닫고 다음 구간을 연다.
    pub fn lap(&mut self, name: &'static str) {
        let now = Instant::now();
        self.laps.push((name, now.duration_since(self.last).as_secs_f64() * 1000.0));
        self.last = now;
    }

    pub fn total_ms(&self) -> f64 {
        self.start.elapsed().as_secs_f64() * 1000.0
    }

    pub fn laps(&self) -> &[(&'static str, f64)] {
        &self.laps
    }

    /// `준비 2.1ms · 캡처 5.4ms · 저장 11.0ms (합 18.5ms)` 모양의 한 줄.
    pub fn summary(&self) -> String {
        let mut s = String::new();
        for (name, ms) in &self.laps {
            if !s.is_empty() {
                s.push_str(" · ");
            }
            s.push_str(&format!("{name} {ms:.1}ms"));
        }
        if s.is_empty() {
            format!("합 {:.1}ms", self.total_ms())
        } else {
            format!("{s} (합 {:.1}ms)", self.total_ms())
        }
    }
}

impl Default for Stopwatch {
    fn default() -> Self {
        Self::new()
    }
}
