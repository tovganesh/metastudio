//! Numbers for tests that are the same in every run.

pub(crate) struct Random(pub u64);

impl Random {
    /// From -1 to 1.
    pub fn next(&mut self) -> f64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) as f64 / (1_u64 << 52) as f64 - 1.0
    }

    pub fn shaken(&mut self, x: &[[f64; 3]], by: f64) -> Vec<[f64; 3]> {
        x.iter().map(|p| p.map(|v| v + by * self.next())).collect()
    }
}
