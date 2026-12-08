use std::time::Duration;

use gpui_kit::component::{
    ActiveTheme as _, IconName,
    button::Button,
    chart::{BarChart, LineChart},
    h_flex, v_flex,
};
use gpui_kit::*;

use super::{group, masthead, meta};

const SAMPLES: usize = 120;
const TICK: Duration = Duration::from_millis(100);
const STAGES: [&str; 5] = ["dns", "connect", "tls", "server", "download"];
const STAGE_BASE: [f64; 5] = [21.0, 54.0, 8.0, 19.0, 4.0];
const BUDGET_MS: f64 = 150.0;

#[derive(Clone)]
struct Sample {
    label: SharedString,
    ms: f64,
}

#[derive(Clone)]
struct Stage {
    name: &'static str,
    ms: f64,
}

pub struct ChartsSection {
    requests: Vec<Sample>,
    stages: Vec<Stage>,
    seed: u64,
    tick: u64,
    paused: bool,
    visible: bool,
    _ticker: Option<Task<()>>,
}

impl ChartsSection {
    pub fn new() -> Self {
        let mut this = Self {
            requests: Vec::with_capacity(SAMPLES),
            stages: STAGES.iter().zip(STAGE_BASE).map(|(name, ms)| Stage { name, ms }).collect(),
            seed: 0x9E37_79B9_7F4A_7C15,
            tick: 0,
            paused: false,
            visible: false,
            _ticker: None,
        };
        for _ in 0..SAMPLES {
            this.step();
        }
        this
    }

    /// Runs the fake monitor only while the section is on screen and not paused.
    pub fn set_visible(&mut self, visible: bool, cx: &mut Context<Self>) {
        self.visible = visible;
        self.sync_ticker(cx);
    }

    fn sync_ticker(&mut self, cx: &mut Context<Self>) {
        let live = self.visible && !self.paused;
        if !live {
            self._ticker = None;
        } else if self._ticker.is_none() {
            self._ticker = Some(cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor().timer(TICK).await;
                    let alive = this.update(cx, |this, cx| {
                        this.step();
                        cx.notify();
                    });
                    if alive.is_err() {
                        break;
                    }
                }
            }));
        }
    }

    fn noise(&mut self) -> f64 {
        // xorshift64, plenty for a fake latency graph.
        self.seed ^= self.seed << 13;
        self.seed ^= self.seed >> 7;
        self.seed ^= self.seed << 17;
        (self.seed >> 11) as f64 / (1u64 << 53) as f64
    }

    fn step(&mut self) {
        self.tick += 1;
        let wave = ((self.tick as f64) / 9.0).sin() * 12.0;
        let spike = if self.noise() > 0.965 { 90.0 + self.noise() * 80.0 } else { 0.0 };
        let ms = 106.0 + wave + self.noise() * 18.0 + spike;
        if self.requests.len() == SAMPLES {
            self.requests.remove(0);
        }
        self.requests.push(Sample { label: format!("{}", self.tick).into(), ms });
        for (ix, base) in STAGE_BASE.iter().enumerate() {
            let jitter = (self.noise() - 0.5) * base * 0.25;
            self.stages[ix].ms = base + jitter;
        }
    }

    fn stats(&self) -> (f64, f64, usize) {
        let avg = self.requests.iter().map(|s| s.ms).sum::<f64>() / self.requests.len() as f64;
        let worst = self.requests.iter().map(|s| s.ms).fold(0.0, f64::max);
        (avg, worst, self.requests.iter().filter(|s| s.ms > BUDGET_MS).count())
    }
}

impl Render for ChartsSection {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let (avg, worst, slow) = self.stats();
        let paused = self.paused;
        let bar = theme.chart_1;
        div()
            .child(masthead(
                "charts",
                "08 / display",
                "Charts",
                "A fake request-latency trace, ten samples a second, against a 150 ms budget.",
                cx,
            ))
            .child(
                group("latency", "latency, ms", cx)
                    .child(
                        h_flex()
                            .gap_6()
                            .items_end()
                            .child(figure("slow", "over budget", format!("{slow}"), cx))
                            .child(figure("avg", "avg ms", format!("{avg:.1}"), cx))
                            .child(figure("worst", "worst ms", format!("{worst:.1}"), cx))
                            .child(div().flex_1())
                            .child(
                                Button::new("pause-trace")
                                    .outline()
                                    .icon(if paused { IconName::Play } else { IconName::Pause })
                                    .label(if paused { "Resume" } else { "Pause" })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.paused = !this.paused;
                                        this.sync_ticker(cx);
                                        cx.notify();
                                    })),
                            ),
                    )
                    .child(
                        div().h(rems(12.)).child(
                            LineChart::new(self.requests.clone())
                                .id("latency-trace")
                                .accessibility_label("Request latency over the last 12 seconds")
                                .x(|s: &Sample| s.label.clone())
                                .y(|s: &Sample| s.ms)
                                .x_axis(false)
                                .y_axis(true)
                                .y_domain(0.0, 330.0)
                                .y_tick_count(4)
                                .reference_line(BUDGET_MS)
                                .linear()
                                .stroke(theme.chart_1)
                                .name("Latency")
                                .tooltip_value(|_, ms| format!("{ms:.1} ms").into()),
                        ),
                    ),
            )
            .child(
                group("stages", "time per stage, ms", cx).child(
                    div().h(rems(10.)).child(
                        BarChart::new(self.stages.clone())
                            .id("stage-bars")
                            .accessibility_label("Time per request stage")
                            .band(|p: &Stage| SharedString::from(p.name))
                            .value(|p: &Stage| p.ms)
                            .label(|p: &Stage| format!("{:.0}", p.ms))
                            .fill(move |_, _, _, _| bar)
                            .appear(false),
                    ),
                ),
            )
    }
}

fn figure(key: &'static str, label: &'static str, value: String, cx: &App) -> impl IntoElement {
    let theme = cx.theme();
    v_flex()
        .gap_1()
        .child(meta((key, 0usize), label, cx))
        .child(
            div()
                .text_xl()
                .font_family(theme.mono_font_family.clone())
                .font_weight(FontWeight::MEDIUM)
                .child(Text::new((key, 1usize).into(), value.into())),
        )
}
