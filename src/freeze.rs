use serde::{Deserialize, Serialize};

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct FreezeStyle {
    pub jitter: bool,
    pub ping_pong: bool,
    pub zoom: bool,
    pub glitch: bool,
    pub audio: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub datamosh: bool,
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
            datamosh: true,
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
    fn visuals(self) -> [bool; 5] {
        [
            self.jitter,
            self.ping_pong,
            self.zoom,
            self.glitch,
            self.datamosh,
        ]
    }
    pub fn count(self) -> usize {
        self.visual_count() + usize::from(self.audio)
    }
    pub(crate) fn visual_count(self) -> usize {
        self.visuals().into_iter().filter(|v| *v).count()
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
fn grain(
    pcm: &mut (impl std::io::Read + std::io::Seek),
    start: usize,
    end: usize,
) -> std::io::Result<(usize, usize)> {
    let size = (end - start).min(1536);
    if size == 0 {
        return Ok((start, 0));
    }
    pcm.seek(std::io::SeekFrom::Start(start as u64 * 4))?;
    let mut window = [0u8; 1536 * 4];
    let mut best = start;
    let mut energy = 0.;
    let mut next = start;
    let mut missing = size;
    loop {
        let data = &mut window[..size * 4];
        data.copy_within(missing * 4.., 0);
        pcm.read_exact(&mut data[(size - missing) * 4..])?;
        let level: f32 = data
            .as_chunks::<4>()
            .0
            .iter()
            .map(|&b| {
                let v = f32::from_le_bytes(b);
                v * v
            })
            .sum();
        if level > energy {
            best = next;
            energy = level
        }
        missing = (end - size - next).min(48);
        if missing == 0 {
            break;
        }
        next += missing;
    }
    Ok((best, size))
}

pub(crate) fn audio(
    pcm: &mut (impl std::io::Read + std::io::Seek),
    start: usize,
    end: usize,
    total: usize,
) -> std::io::Result<String> {
    let (at, size) = grain(pcm, start, end)?;
    if size < 2 {
        return Ok(format!(",volume=0,apad,atrim=end_sample={total}"));
    }
    let fade = 48.min(size / 2);
    Ok(format!(
        ",atrim=start_sample={}:end_sample={},asetpts=PTS-STARTPTS,afade=t=in:ss=0:ns={fade},afade=t=out:ss={}:ns={fade},aloop=loop={}:size={size},atrim=end_sample={total},asetpts=N/SR/TB,volume=0.8",
        at - start,
        at - start + size,
        size - fade,
        (total - 1) / size
    ))
}
#[test]
fn grain_stays_within_the_block() {
    let mut pcm = vec![0.; 7000];
    pcm[0..1000].fill(1.);
    pcm[3000..4700].fill(0.25);
    let mut pcm = std::io::Cursor::new(
        pcm.into_iter()
            .flat_map(f32::to_le_bytes)
            .collect::<Vec<_>>(),
    );
    let (i, n) = grain(&mut pcm, 1500, 6500).unwrap();
    assert_eq!(n, 1536);
    assert!(i >= 3000 && i + n <= 4700);
    assert_eq!(grain(&mut pcm, 5200, 5400).unwrap(), (5200, 200));
}

// Keep style choices independent of the RNG used to locate speech and pauses.
pub(crate) struct StylePicker {
    seed: u64,
    uses: [usize; 5],
    last: [bool; 5],
}

impl StylePicker {
    pub fn new(seed: u64) -> Self {
        Self {
            seed: seed ^ 0x9e3779b97f4a7c15,
            uses: [0; 5],
            last: [false; 5],
        }
    }

    pub fn pick(&mut self, mut allowed: FreezeStyle, frames: usize) -> FreezeStyle {
        use crate::plan::random;
        allowed.ping_pong &= frames >= 3;
        // Audio is an explicit choice, independent of the visual style draw.
        let flags = allowed.visuals();
        if allowed.visual_count() <= 1 {
            self.last = flags;
            return allowed;
        }
        let mut size = 1 + (random(&mut self.seed) % 2) as usize;
        if size == 2 && flags == self.last && allowed.visual_count() == 2 {
            size = 1;
        }
        let previous = self.last;
        let mut chosen = [false; 5];
        for slot in 0..size {
            let index = (0..flags.len())
                .filter(|&i| flags[i] && !chosen[i])
                .filter(|&i| {
                    let mut candidate = chosen;
                    candidate[i] = true;
                    slot + 1 < size || candidate != previous
                })
                .min_by_key(|&i| (self.uses[i], random(&mut self.seed)))
                .expect("one or two available styles");
            chosen[index] = true;
            self.uses[index] += 1;
        }
        self.last = chosen;
        let [jitter, ping_pong, zoom, glitch, datamosh] = chosen;
        FreezeStyle {
            jitter,
            ping_pong,
            zoom,
            glitch,
            audio: allowed.audio,
            datamosh,
        }
    }
}

#[test]
fn random_subsets_respect_every_allowed_mask() {
    for mask in 0u8..64 {
        let allowed = FreezeStyle {
            jitter: mask & 1 != 0,
            ping_pong: mask & 2 != 0,
            zoom: mask & 4 != 0,
            glitch: mask & 8 != 0,
            audio: mask & 16 != 0,
            datamosh: mask & 32 != 0,
        };
        let mut picker = StylePicker::new(47);
        let mut seen = [false; 5];
        let mut previous = None;
        for i in 0..64 {
            let frames = if i % 3 == 0 { 2 } else { 6 };
            let style = picker.pick(allowed, frames);
            let mut possible = allowed;
            possible.ping_pong &= frames >= 3;
            assert_eq!(style.audio, allowed.audio);
            if possible.visual_count() <= 1 {
                assert_eq!(style, possible);
            } else {
                assert!((1..=2).contains(&style.visual_count()));
                assert_ne!(previous, Some(style));
            }
            previous = Some(style);
            for (index, on) in style.visuals().into_iter().enumerate() {
                assert!(!on || possible.visuals()[index]);
                seen[index] |= on;
            }
        }
        assert_eq!(seen, allowed.visuals());
    }
}

#[test]
fn random_freeze_preserves_audio_without_changing_visuals() {
    let mut voiced = StylePicker::new(42);
    let mut silent = StylePicker::new(42);
    for frames in [6, 4, 2, 1, 6, 9, 10, 6] {
        let on = voiced.pick(FreezeStyle::all(), frames);
        let off = silent.pick(
            FreezeStyle {
                audio: false,
                ..FreezeStyle::all()
            },
            frames,
        );
        assert!(
            on.audio && !off.audio,
            "Unexpected audio flags: {on:?} / {off:?}"
        );
        assert_eq!(FreezeStyle { audio: false, ..on }, off);
    }
}
