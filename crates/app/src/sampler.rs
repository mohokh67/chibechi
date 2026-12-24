//! The sampler: takes a Sample at the update rate and records it to History,
//! for as long as ChiBeChi runs, with or without a window. The Sample is taken
//! on a background thread, so the UI never waits for macOS.

use std::error::Error;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use chibechi::platform::MacPlatform;
use chibechi_core::{HISTORY_SIZE_CAP, History, HistoryError, Monitor, UpdateRate};
use gpui::{App, AppContext, Context, Entity, Global, Subscription, Task};

use crate::{settings, support_folder};

const HISTORY_FILE: &str = "history.sqlite";

/// The Monitor, shared by the sampling thread and the windows.
#[derive(Clone)]
pub struct SharedMonitor(Arc<Mutex<Monitor<MacPlatform>>>);

impl SharedMonitor {
    /// Waits for the sampling thread to finish its Sample, if it is taking
    /// one, and gives the Monitor.
    pub fn lock(&self) -> MutexGuard<'_, Monitor<MacPlatform>> {
        // A panic while sampling leaves the Monitor usable.
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Runs the sampling loop at the update rate in the Settings.
struct Sampler {
    monitor: SharedMonitor,
    update_rate: UpdateRate,
    _sampling: Task<()>,
    _settings_changed: Subscription,
    _quitting: Subscription,
}

struct CurrentSampler(Entity<Sampler>);

impl Global for CurrentSampler {}

/// Opens History and starts sampling.
pub fn init(cx: &mut App) {
    let sampler = cx.new(Sampler::new);
    cx.set_global(CurrentSampler(sampler));
}

/// The Monitor, with the Samples taken so far.
pub fn monitor(cx: &App) -> SharedMonitor {
    cx.global::<CurrentSampler>().0.read(cx).monitor.clone()
}

/// Calls `on_sample` after each new Sample.
pub fn observe<V: 'static>(
    cx: &mut Context<V>,
    mut on_sample: impl FnMut(&mut V, &mut Context<V>) + 'static,
) -> Subscription {
    let sampler = cx.global::<CurrentSampler>().0.clone();
    cx.observe(&sampler, move |view, _, cx| on_sample(view, cx))
}

impl Sampler {
    fn new(cx: &mut Context<Self>) -> Self {
        let monitor = SharedMonitor(Arc::new(Mutex::new(open_monitor())));
        let update_rate = settings::get(cx).update_rate;
        Self {
            _sampling: Self::sample_every(update_rate.interval(), monitor.clone(), cx),
            monitor,
            update_rate,
            _settings_changed: settings::observe(cx, Self::settings_changed),
            _quitting: cx.on_app_quit(|this, _| {
                this.save_minute_in_progress();
                async {}
            }),
        }
    }

    /// Saves the minute in progress to History when ChiBeChi quits, so that
    /// minute keeps its average.
    fn save_minute_in_progress(&self) {
        if let Some(history) = self.monitor.lock().history_mut()
            && let Err(error) = history.save_minute_in_progress()
        {
            eprintln!("ChiBeChi could not save the last minute to History: {error}");
        }
    }

    /// Takes a Sample now and then every `interval`, until the task is
    /// dropped. This is the only place that sets how often ChiBeChi samples.
    /// Observers hear of each Sample. While no window is visible, gpui draws
    /// nothing, so only the sampling goes on.
    fn sample_every(
        interval: Duration,
        monitor: SharedMonitor,
        cx: &mut Context<Self>,
    ) -> Task<()> {
        cx.spawn(async move |this, cx| {
            let mut reported: Option<HistoryError> = None;
            loop {
                let sampled = monitor.clone();
                let error = cx
                    .background_executor()
                    .spawn(async move {
                        let mut monitor = sampled.lock();
                        monitor.take_sample();
                        monitor.history_error().cloned()
                    })
                    .await;
                // Report a History failure once, not every second.
                if error != reported {
                    if let Some(error) = &error {
                        eprintln!("ChiBeChi could not save a Sample to History: {error}");
                    }
                    reported = error;
                }
                if this.update(cx, |_, cx| cx.notify()).is_err() {
                    break;
                }
                cx.background_executor().timer(interval).await;
            }
        })
    }

    fn settings_changed(&mut self, cx: &mut Context<Self>) {
        let update_rate = settings::get(cx).update_rate;
        if update_rate != self.update_rate {
            self.update_rate = update_rate;
            // Dropping the old task stops its loop.
            self._sampling = Self::sample_every(update_rate.interval(), self.monitor.clone(), cx);
        }
    }
}

/// A Monitor that records to the History file, or, when History cannot
/// open, one that keeps Samples in memory only.
fn open_monitor() -> Monitor<MacPlatform> {
    let platform = MacPlatform::new();
    match open_history() {
        Ok(history) => Monitor::with_history(platform, history),
        Err(error) => {
            eprintln!("ChiBeChi could not open its History, so it saves no Samples: {error}");
            Monitor::new(platform)
        }
    }
}

fn open_history() -> Result<History, Box<dyn Error>> {
    let path = support_folder::prepare(HISTORY_FILE)?;
    Ok(History::open(&path, HISTORY_SIZE_CAP)?)
}
