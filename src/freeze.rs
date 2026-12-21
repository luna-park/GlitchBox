use serde::{Deserialize, Serialize};

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct FreezeStyle {
    pub jitter: bool,
    pub ping_pong: bool,
    pub zoom: bool,
    pub glitch: bool,
    pub audio: bool,
}
impl FreezeStyle {
    pub(crate) fn is_classic(&self) -> bool {
        *self == Self::default()
    }
    pub fn all() -> Self {
        Self {
            jitter: true,
            ping_pong: true,
            zoom: true,
            glitch: true,
            audio: true,
        }
    }
    pub fn signal() -> Self {
        Self {
            jitter: true,
            glitch: true,
            audio: true,
            ..Default::default()
        }
    }
    pub fn count(self) -> usize {
        [
            self.jitter,
            self.ping_pong,
            self.zoom,
            self.glitch,
            self.audio,
        ]
        .into_iter()
        .filter(|v| *v)
        .count()
    }

    // End the source on C, then run B A B C. Loop is a motion effect only.
    pub(crate) fn video(self, frames: usize, total: usize) -> String {
        let mut filter = if self.ping_pong && frames >= 3 {
            format!(
                ",trim=start_frame={},loop=loop=1:size=3,trim=end_frame=4,shuffleframes=1 0 1 2,loop=loop={}:size=4,trim=end_frame={total}",
                frames - 3,
                (total - 1) / 4
            )
        } else {
            format!(
                ",trim=start_frame={},loop=loop={}:size=1",
                frames - 1,
                total - 1
            )
        };
        if self.jitter || self.zoom {
            let ramp = if self.zoom {
                format!("0.035*on/{}", (total - 1).max(1))
            } else {
                "0".into()
            };
            let (dx, dy) = if self.jitter {
                ("3*sin(on*2.4+1)", "2*cos(on*1.7)")
            } else {
                ("0", "0")
            };
            // Sample inside the frame even at the extremes of the shake.
            let x = if self.jitter {
                format!("W*({ramp})+3")
            } else {
                format!("W*({ramp})")
            };
            let y = if self.jitter {
                format!("H*({ramp})+2")
            } else {
                format!("H*({ramp})")
            };
            filter += &format!(
                ",perspective=eval=frame:x0='{x}+{dx}':x1='W-({x})+{dx}':x2='{x}+{dx}':x3='W-({x})+{dx}':y0='{y}+{dy}':y1='{y}+{dy}':y2='H-({y})+{dy}':y3='H-({y})+{dy}'"
            );
        }
        if self.glitch {
            let burst = total / 3;
            let band = "W*(0.036*between(Y/H,0.31,0.39)-0.02*between(Y/H,0.63,0.66))";
            filter += &format!(
                ",format=gbrp,geq=r='r(X+{band}+4,Y)':g='g(X+{band},Y)':b='b(X+{band}-4,Y)':enable='between(n,{burst},{})',format=yuv420p",
                burst + usize::from(total >= 8)
            );
        }
        filter
    }
}

// Select a voiced 32 ms grain. Each join is tapered over 1 ms.
pub(crate) fn grain(pcm: &[f32], start: usize, end: usize) -> (usize, usize) {
    let size = (end - start).min(1536);
    let mut best = start;
    let mut energy = 0.;
    if size == 0 || end > pcm.len() {
        return (best, size);
    }
    for i in (start..=end - size)
        .step_by(48)
        .chain(std::iter::once(end - size))
    {
        let level: f32 = pcm[i..i + size].iter().map(|x| x * x).sum();
        if level > energy {
            best = i;
            energy = level
        }
    }
    (best, size)
}

pub(crate) fn audio(pcm: &[f32], start: usize, end: usize, total: usize) -> String {
    let (at, size) = grain(pcm, start, end);
    if size < 2 {
        return format!(",volume=0,apad,atrim=end_sample={total}");
    }
    let fade = 48.min(size / 2);
    format!(
        ",atrim=start_sample={}:end_sample={},asetpts=PTS-STARTPTS,afade=t=in:ss=0:ns={fade},afade=t=out:ss={}:ns={fade},aloop=loop={}:size={size},atrim=end_sample={total},asetpts=N/SR/TB,volume=0.8",
        at - start,
        at - start + size,
        size - fade,
        (total - 1) / size
    )
}
#[test]
fn grain_stays_within_the_block() {
    let mut pcm = vec![0.; 7000];
    pcm[0..1000].fill(1.);
    pcm[3000..4700].fill(0.25);
    let (i, n) = grain(&pcm, 1500, 6500);
    assert_eq!(n, 1536);
    assert!(i >= 3000 && i + n <= 4700);
    assert_eq!(grain(&pcm, 5200, 5400), (5200, 200));
}
