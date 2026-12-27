//! The Diagnosis page: why this Mac is slow, as ranked Findings, each with
//! its evidence, a small chart, a plain-words explanation, when the slowness
//! started and a next step button. With no Findings it says clearly that
//! nothing slows the Mac.

use std::time::{Duration, UNIX_EPOCH};

use chibechi_core::{
    ActionCheck, ActionReport, Chart, Check, DIAGNOSIS_SPAN, Evidence, Finding, Level, NextStep,
    ProcessAction, Subject, Timestamp, TopUser, Unit, Value,
};
use gpui::{
    AnyElement, App, Context, EventEmitter, InteractiveElement, IntoElement, ParentElement, Render,
    SharedString, StatefulInteractiveElement, Styled, WeakEntity, Window, div, px, relative,
};
use gpui_component::{
    ActiveTheme, Disableable, Sizable, button::Button, h_flex, scroll::ScrollableElement, v_flex,
};

use crate::app_icon;
use crate::metric_view::{level_chip, plain_words_tooltip};
use crate::palette::level_area;
use crate::process_actions::{self, RunAction};
use crate::surface::{card, card_title, section_title};

/// How many bars a Finding's chart has over the last 10 minutes.
const CHART_BARS: usize = 60;

/// The height of a Finding's chart.
const CHART_HEIGHT: f32 = 48.;

/// The Diagnosis page. `MainWindow` gives it a new Diagnosis after each
/// Sample while it is on show.
pub struct DiagnosisPage {
    findings: Vec<Finding>,
    /// How far back the checks looked.
    covers: Duration,
    /// The newest Process Action the user ran, and its result.
    last_action: Option<ActionReport>,
}

impl EventEmitter<RunAction> for DiagnosisPage {}

impl DiagnosisPage {
    pub fn new() -> Self {
        Self {
            findings: Vec::new(),
            covers: Duration::ZERO,
            last_action: None,
        }
    }

    /// Shows the Findings of the newest Diagnosis, whose checks looked back
    /// as far as `covers`.
    pub fn show(&mut self, findings: Vec<Finding>, covers: Duration, cx: &mut Context<Self>) {
        if self.findings != findings || self.covers != covers {
            self.findings = findings;
            self.covers = covers;
            cx.notify();
        }
    }

    /// Shows the result of the newest Process Action.
    pub fn show_last_action(&mut self, report: Option<&ActionReport>, cx: &mut Context<Self>) {
        if self.last_action.as_ref() != report {
            self.last_action = report.cloned();
            cx.notify();
        }
    }
}

impl Render for DiagnosisPage {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let page = cx.weak_entity();
        let body = if self.findings.is_empty() {
            nothing_wrong(self.covers, cx).into_any_element()
        } else {
            v_flex()
                .gap_4()
                .children(
                    self.findings
                        .iter()
                        .enumerate()
                        .map(|(index, finding)| finding_card(index, finding, &page, cx)),
                )
                .into_any_element()
        };

        v_flex()
            .id("diagnosis-page")
            .size_full()
            .p_6()
            .gap_4()
            .child(muted(
                format!(
                    "Why is this Mac slow? Fixed rules check the last {} of Samples, on this \
                     Mac only. ChiBeChi suggests a next step, but nothing runs until you click \
                     it.",
                    duration_text(DIAGNOSIS_SPAN)
                ),
                cx,
            ))
            .children(
                self.last_action
                    .as_ref()
                    .map(|report| process_actions::result_line(report, cx)),
            )
            .child(body)
            .overflow_y_scrollbar()
    }
}

/// What the page shows when no check found a cause of slowness in the
/// `covers` they looked back.
fn nothing_wrong(covers: Duration, cx: &App) -> impl IntoElement {
    let checks: Vec<&str> = Check::ALL.iter().map(|check| check.name()).collect();
    let looked = if covers >= DIAGNOSIS_SPAN {
        format!("in the last {}", duration_text(DIAGNOSIS_SPAN))
    } else {
        format!(
            "in the {} since ChiBeChi started. The checks look back up to {}",
            duration_text(covers),
            duration_text(DIAGNOSIS_SPAN)
        )
    };
    card("nothing-wrong", cx)
        .items_start()
        .child(level_chip("Nothing wrong", Level::Green))
        .child(section_title("Nothing slows this Mac down"))
        .child(muted(
            format!(
                "No check found a cause of slowness {looked}. Checks: {}.",
                checks.join(", ")
            ),
            cx,
        ))
}

/// One Finding: its Level, title and start, the explanation, the evidence
/// and top users, the chart, and the next step.
fn finding_card(
    index: usize,
    finding: &Finding,
    page: &WeakEntity<DiagnosisPage>,
    cx: &App,
) -> impl IntoElement {
    let top_users = (!finding.top_users.is_empty()).then(|| {
        let title = match finding.check {
            Check::Cpu | Check::Heat | Check::BackgroundJob => "Top CPU users",
            Check::Memory => "Top memory users",
            Check::Gpu => "Top GPU users",
            Check::Disk => "Top disk users",
        };
        v_flex()
            .flex_1()
            .min_w_0()
            .gap_1()
            .child(card_title(title))
            .children(finding.top_users.iter().map(top_user_row))
    });

    card(("finding", index), cx)
        .child(
            h_flex()
                .flex_wrap()
                .justify_between()
                .items_start()
                .gap_x_4()
                .child(
                    h_flex()
                        .min_w_0()
                        .gap_2()
                        .child(impact(finding.level))
                        .children(title_icon(finding))
                        .child(section_title(finding.title.clone()).min_w_0()),
                )
                .child(muted(slow_since(finding), cx)),
        )
        .child(div().child(finding.explanation.clone()))
        .child(
            h_flex()
                .items_start()
                .gap_6()
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .gap_1()
                        .children(finding.evidence.iter().map(evidence_row)),
                )
                .children(top_users),
        )
        .children(finding.idle_note.clone().map(|note| muted(note, cx)))
        .child(small_chart(&finding.chart, cx))
        .children(
            finding
                .next_step
                .as_ref()
                .map(|step| next_step_button(index, step, page, cx)),
        )
}

/// How much the Finding slows the Mac, as a chip in its Level color.
pub fn impact(level: Level) -> impl IntoElement {
    let text = match level {
        Level::Red => "Slows the Mac a lot",
        Level::Yellow => "Slows the Mac",
        Level::Green => "Normal",
    };
    level_chip(text, level)
}

/// The icon of the App that the title of `finding` names, or whose Process it
/// names. No blank stands in for it: titles are not in one line.
pub fn title_icon(finding: &Finding) -> Option<AnyElement> {
    let app_bundle = finding.app_bundle.as_deref()?;
    Some(app_icon::icon(Some(app_bundle)).into_any_element())
}

fn top_user_row(user: &TopUser) -> impl IntoElement {
    h_flex()
        .justify_between()
        .gap_4()
        .child(app_icon::named(
            user.app_bundle.as_deref(),
            user.name.clone(),
        ))
        .child(user.value.clone())
}

fn evidence_row(evidence: &Evidence) -> impl IntoElement {
    h_flex()
        .justify_between()
        .gap_4()
        .child(div().min_w_0().truncate().child(evidence.label.clone()))
        .child(evidence.value.clone())
}

/// When the slowness started and how long it has lasted: "Slow since 14:02,
/// for 4 minutes".
pub fn slow_since(finding: &Finding) -> String {
    let newest = finding
        .chart
        .points
        .last()
        .map_or(finding.since, |point| point.timestamp);
    format!(
        "Slow since {}, for {}",
        clock_time(finding.since),
        duration_text(newest.duration_since(finding.since))
    )
}

/// A time span in words: "45 seconds", "1 minute", "4 minutes".
pub fn duration_text(duration: Duration) -> String {
    match duration.as_secs() {
        1 => String::from("1 second"),
        seconds @ 0..60 => format!("{seconds} seconds"),
        60..120 => String::from("1 minute"),
        seconds => format!("{} minutes", seconds / 60),
    }
}

/// `timestamp` as a clock time in this Mac's time zone, such as "14:02".
fn clock_time(timestamp: Timestamp) -> String {
    let millis = timestamp
        .duration_since(Timestamp::from(UNIX_EPOCH))
        .as_millis();
    i64::try_from(millis)
        .ok()
        .and_then(|millis| jiff::Timestamp::from_millisecond(millis).ok())
        .map_or_else(
            || String::from("an unknown time"),
            |time| {
                time.to_zoned_datetime(jiff::tz::TimeZone::system())
                    .strftime("%H:%M")
                    .to_string()
            },
        )
}

/// The chart of a Finding: one bar per 10 seconds of the last 10 minutes,
/// filled up to the highest value of those seconds in its Level's color and
/// pattern. A Level that macOS reports itself fills each bar. A stretch with
/// no value stays empty, never 0.
fn small_chart(chart: &Chart, cx: &App) -> impl IntoElement {
    let metric = chart.metric;
    let bar_span = DIAGNOSIS_SPAN / CHART_BARS as u32;
    let mut highest: [Option<f64>; CHART_BARS] = [None; CHART_BARS];
    if let Some(newest) = chart.points.last().map(|point| point.timestamp) {
        for point in &chart.points {
            let from_end = (newest.duration_since(point.timestamp).as_millis()
                / bar_span.as_millis()) as usize;
            if let (Some(bar), Some(&value)) = (
                CHART_BARS.checked_sub(from_end + 1),
                point.value.available(),
            ) {
                highest[bar] = Some(highest[bar].map_or(value, |high| high.max(value)));
            }
        }
    }
    let top = metric.unit.full_scale().unwrap_or_else(|| {
        highest
            .iter()
            .flatten()
            .copied()
            .fold(0.0, f64::max)
            .max(f64::MIN_POSITIVE)
    });
    let bars = highest.map(|value| {
        let bar = div()
            .flex_1()
            .h_full()
            .relative()
            .rounded_sm()
            .border_1()
            .border_color(cx.theme().border);
        let Some(value) = value else {
            return bar;
        };
        let fill = metric
            .level(&Value::Available(value))
            .map_or_else(|| div().bg(cx.theme().muted_foreground), level_area);
        let height = if metric.unit == Unit::Level {
            1.0
        } else {
            (value / top).clamp(0.0, 1.0)
        };
        bar.child(
            fill.absolute()
                .bottom_0()
                .left_0()
                .right_0()
                .h(relative(height as f32)),
        )
    });

    v_flex()
        .gap_1()
        .child(
            h_flex()
                .id("chart")
                .h(px(CHART_HEIGHT))
                .gap_px()
                .children(bars)
                .tooltip(plain_words_tooltip(format!(
                    "{}: the highest value in each {} of the last {}.",
                    metric.name,
                    duration_text(bar_span),
                    duration_text(DIAGNOSIS_SPAN)
                ))),
        )
        .child(
            h_flex()
                .justify_between()
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child(format!("{} min ago", DIAGNOSIS_SPAN.as_secs() / 60))
                .child("now"),
        )
}

/// The next step's button. Nothing happens until the user clicks it.
fn next_step_button(
    index: usize,
    step: &NextStep,
    page: &WeakEntity<DiagnosisPage>,
    cx: &App,
) -> AnyElement {
    match step {
        NextStep::ProcessAction { subject, action } => {
            process_action_button(index, step.label(), subject, *action, page, cx)
                .into_any_element()
        }
        NextStep::OpenSettings(pane) => {
            // The URL comes only from the fixed list of panes in the core.
            let url = pane.url();
            Button::new(("next-step", index))
                .label(step.label())
                .small()
                .tooltip(format!(
                    "Opens {} settings in System Settings. Nothing changes until you change it there.",
                    pane.name()
                ))
                .on_click(move |_, _, cx| cx.open_url(url))
                .into_any_element()
        }
    }
}

/// A next step that is a Process Action. It asks for the action the way the
/// Processes page does: it is off and says why when the action is blocked,
/// and a Force Kill would ask for confirmation first.
fn process_action_button(
    index: usize,
    label: String,
    subject: &Subject,
    action: ProcessAction,
    page: &WeakEntity<DiagnosisPage>,
    cx: &App,
) -> impl IntoElement {
    let blocked = match process_actions::check(subject, action) {
        ActionCheck::Blocked(reason) => Some(reason),
        _ => None,
    };
    let (subject, page) = (subject.clone(), page.clone());
    h_flex()
        .gap_3()
        .child(
            Button::new(("next-step", index))
                .label(label)
                .small()
                .tooltip(action.summary())
                .disabled(blocked.is_some())
                .on_click(move |_, window, cx| {
                    process_actions::request(&subject, action, &page, window, cx);
                }),
        )
        .children(blocked.map(|reason| muted(reason, cx)))
}

pub fn muted(text: impl Into<SharedString>, cx: &App) -> impl IntoElement {
    div()
        .text_sm()
        .text_color(cx.theme().muted_foreground)
        .child(text.into())
}
