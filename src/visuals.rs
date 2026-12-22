use crate::{Effect, Event};
use serde::{Deserialize, Serialize};

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Visuals {
    pub rgb: bool,
    pub vhs: bool,
    pub datamosh: bool,
    pub digital: bool,
    pub whole: bool,
    pub strong: bool,
}

impl Event {
    pub(crate) fn freeze_mosh(&self) -> bool {
        self.effect == Effect::Freeze && self.freeze.datamosh
    }
}
impl Visuals {
    pub(crate) fn needs_mosh(self, events: &[Event]) -> bool {
        (self.datamosh && (self.whole || !events.is_empty()))
            || events.iter().any(Event::freeze_mosh)
    }
    // Resolve the scope before selecting P pictures. Overlapping switches
    // contribute a single interval, with the original output offsets.
    pub(crate) fn mosh_ranges(
        self,
        events: &[Event],
    ) -> impl Iterator<Item = std::ops::Range<usize>> {
        Self::ranges(events)
            .into_iter()
            .zip(events)
            .filter_map(move |(range, event)| {
                (self.datamosh || event.freeze_mosh()).then_some(range)
            })
    }
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }
    pub fn count(self) -> usize {
        [self.rgb, self.vhs, self.datamosh, self.digital]
            .into_iter()
            .filter(|v| *v)
            .count()
    }
    // Address output frames, including both passes of Reverse. A replacement
    // consumes its original pause and does not move subsequent blocks.
    pub(crate) fn ranges(events: &[Event]) -> Vec<std::ops::Range<usize>> {
        let mut shift = 0;
        let mut ranges = Vec::new();
        for e in events {
            let insert = matches!(e.effect, Effect::Insert(_));
            let start = shift + if insert { e.start } else { e.end };
            let len = (e.end - e.start) * e.copies * e.effect.passes();
            ranges.push(start..start + len);
            if !matches!(e.effect,Effect::Insert(i) if !i.extend) {
                shift += len;
            }
        }
        ranges
    }
    fn windows(ranges: impl IntoIterator<Item = std::ops::Range<usize>>) -> String {
        ranges
            .into_iter()
            .map(|r| format!("between(n,{},{})", r.start, r.end - 1))
            .collect::<Vec<_>>()
            .join("+")
    }
    pub(crate) fn append(self, graph: &mut String, events: &[Event]) -> &'static str {
        if !self.needs_mosh(events) && (self.count() == 0 || (!self.whole && events.is_empty())) {
            return "[v]";
        }
        graph.push_str(";[v]");
        if !self.whole {
            graph.push_str("split[clean][fx];[fx]");
        }
        let k = if self.strong { 2 } else { 1 };
        let mut filters = vec!["format=yuv420p".to_owned()];
        if self.needs_mosh(events) {
            graph.push_str("[motion]overlay=eof_action=pass");
            if !self.datamosh {
                graph.push_str(&format!(
                    ":enable='{}'",
                    Self::windows(self.mosh_ranges(events))
                ));
            }
            graph.push(',');
        }
        if self.vhs {
            filters.push(format!("chromashift=cbh={}:crh=-{},noise=alls={}:allf=t+u,drawgrid=w=iw:h=4:t=1:c=black@0.12",2*k,k,7*k));
        }
        if self.rgb {
            filters.push(format!(
                "format=gbrp,rgbashift=rh={0}:bh=-{0},format=yuv420p",
                5 * k
            ));
        }
        graph.push_str(&filters.join(","));
        if self.digital {
            // Two independently moving scan bands, each sampled at its display height.
            for (i, (rate, div)) in [(7, 14), (13, 32)].into_iter().enumerate() {
                let y = format!("2*floor((ih-oh)*mod(t*{rate},1)/2)");
                let dest = y.replace("ih-oh", "main_h-overlay_h");
                let dx = if i == 0 { 24 * k } else { -42 * k };
                graph.push_str(&format!(",split[base{i}][band{i}];[band{i}]crop=iw:max(2\\,2*floor(ih/{div}/2)):0:'{y}'[strip{i}];[base{i}][strip{i}]overlay=x='{dx}*cos(t*27)':y='{dest}'"));
            }
        }
        if !self.whole {
            // The final gate keeps the temporal filters warm between short bursts.
            graph.push_str(&format!(
                "[processed];[clean][processed]overlay=enable='{}'",
                Self::windows(Self::ranges(events))
            ));
        }
        graph.push_str("[styled]");
        "[styled]"
    }
}

#[test]
fn output_windows() {
    use crate::insert::Insert;
    let event = |start, effect, copies| Event {
        start,
        end: start + 2,
        effect,
        copies,
        freeze: Default::default(),
        first_insert_s: 0.,
        reason: String::new(),
        source_s: [0., 0.1],
    };
    let events = [
        event(1, Effect::Reverse, 2),
        event(6, Effect::Insert(Insert::default()), 1),
        event(
            10,
            Effect::Insert(Insert {
                extend: true,
                ..Default::default()
            }),
            1,
        ),
        event(14, Effect::Micro, 1),
    ];
    assert_eq!(
        Visuals::windows(Visuals::ranges(&events)),
        "between(n,3,10)+between(n,14,15)+between(n,18,19)+between(n,26,27)"
    );
}

#[test]
fn mosh_scope_preserves_offsets_and_deduplicates() {
    let event = |effect, on| Event {
        effect,
        freeze: crate::FreezeStyle {
            datamosh: on,
            ..Default::default()
        },
        start: 2,
        end: 5,
        copies: 2,
        source_s: [0., 0.1],
        first_insert_s: 0.,
        reason: String::new(),
    };
    let mut events = [
        event(Effect::Reverse, false),
        event(Effect::Freeze, true),
        event(Effect::Freeze, false),
    ];
    events[1].start = 7;
    events[1].end = 10;
    events[2].start = 14;
    events[2].end = 17;
    let mut fx = Visuals {
        whole: true,
        vhs: true,
        ..Default::default()
    };
    assert_eq!(fx.mosh_ranges(&events).collect::<Vec<_>>(), vec![22..28]);
    fx.datamosh = true;
    fx.whole = false;
    assert_eq!(
        fx.mosh_ranges(&events).collect::<Vec<_>>(),
        vec![5..17, 22..28, 35..41]
    );
}
