use serde::{Deserialize, Serialize};

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Effect {
    #[default]
    Stutter,
    Micro,
    Freeze,
    Reverse,
    Insert(crate::insert::Insert),
}
impl Effect {
    pub const ALL: [Effect; 4] = [Self::Stutter, Self::Micro, Self::Freeze, Self::Reverse];
    pub fn passes(self) -> usize {
        if self == Self::Reverse { 2 } else { 1 }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Stutter => "Stutter",
            Self::Micro => "Micro Stutter",
            Self::Freeze => "Freeze",
            Self::Reverse => "Reverse",
            Self::Insert(_) => "Random Insert",
        }
    }
}

impl crate::Event {
    pub fn added_seconds(&self) -> f64 {
        if matches!(self.effect,Effect::Insert(i) if !i.extend) {
            return 0.;
        }
        self.display_seconds()
    }
    pub fn display_seconds(&self) -> f64 {
        (self.source_s[1] - self.source_s[0]) * (self.copies * self.effect.passes()) as f64
    }
    // The result cursor can be inside an inserted copy, including its return leg.
    pub fn source_at(&self, elapsed: f64) -> f64 {
        let [a, b] = self.source_s;
        let width = b - a;
        let phase = elapsed % (width * self.effect.passes() as f64);
        match self.effect {
            Effect::Insert(_) => a,
            Effect::Freeze if self.freeze.ping_pong && self.end - self.start >= 3 => {
                let step = width / (self.end - self.start) as f64;
                let back = [1, 2, 1, 0][((elapsed / step + 1e-5) as usize) % 4];
                (b - back as f64 * step - 0.000001).max(a)
            }
            Effect::Freeze => (b - 0.000001).max(a),
            Effect::Reverse if phase < width => (b - phase - 0.000001).max(a),
            Effect::Reverse => a + (phase - width),
            _ => a + phase,
        }
    }
}
