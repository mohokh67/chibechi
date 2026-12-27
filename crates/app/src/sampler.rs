//! The sampler: takes a Sample at the update rate, or less often while the main
//! window is closed, and records it to History, and in record mode to a Sample
//! file, for as long as ChiBeChi runs. The Sample is taken on a background
//! thread, so the UI never waits for macOS.

use std::error::Error;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use chibechi::platform::MacPlatform;
use chibechi_core::{
    HISTORY_SIZE_CAP, History, HistoryError, Monitor, OnShow, SampleTimes, UpdateRate,
};
use gpui::{App, AppContext, Context, Entity, Global, Subscription, Task};

use crate::recorder::Recorder;
use crate::{settings, support_folder};

const HISTORY_FILE: &str = "history.sqlite";

/// The Monitor, shared by the sampling thread and the windows.
pub type SharedMonitor = chibechi_core::SharedMonitor<MacPlatform>;

/// Runs the sampling loop.
struct Sampler {
    monitor: SharedMonitor,
    /// Record mode's Sample file, shared with the sampling thread.
    recorder: Arc<Mutex<Recorder>>,
    /// The update rate in the Settings.
    update_rate: UpdateRate,
    /// What the main window has on show, which decides what Samples read and
    /// how often the loop takes one.
    on_show: OnShow,
    /// Whether the Monitor looks up host names, as the Settings say.
    looks_up_host_names: bool,
    /// Whether the loop is at a Sample now, not between two of them.
    taking_sample: bool,
    _sampling: Task<()>,
    _settings_changed: Subscription,
    _quitting: Subscription,
}

struct CurrentSampler(Entity<Sampler>);

impl Global for CurrentSampler {}

/// Opens History and starts sampling.
pub fn init(cx: &mut App) {
    start(open_monitor(), cx);
}

/// Starts sampling with a Monitor that saves nothing, for a test of what uses
/// the sampler.
#[cfg(test)]
pub fn init_unsaved(cx: &mut App) {
    start(Monitor::new(MacPlatform::new()), cx);
}

/// A folder with a History file of its own for one test, deleted afterwards.
#[cfg(test)]
pub struct HistoryFolder(std::path::PathBuf);

#[cfg(test)]
impl HistoryFolder {
    pub fn new(test: &str) -> Self {
        let folder = std::env::temp_dir().join(format!("chibechi-{test}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        Self(folder)
    }

    pub fn open(&self) -> History {
        History::open(&self.0.join(HISTORY_FILE), HISTORY_SIZE_CAP).unwrap()
    }
}

#[cfg(test)]
impl Drop for HistoryFolder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Starts sampling with a Monitor that records to `history`, for a test of
/// what reads it.
#[cfg(test)]
pub fn init_with_history(history: History, cx: &mut App) {
    start(Monitor::with_history(MacPlatform::new(), history), cx);
}

fn start(monitor: Monitor<MacPlatform>, cx: &mut App) {
    let sampler = cx.new(|cx| Sampler::new(monitor, cx));
    cx.set_global(CurrentSampler(sampler));
}

/// The Monitor, with the Samples taken so far.
pub fn monitor(cx: &App) -> SharedMonitor {
    cx.global::<CurrentSampler>().0.read(cx).monitor.clone()
}

/// Has the next Samples read what `on_show` needs and no more, and come as
/// often as it needs. The main window calls it each time what it has on show
/// changes, and nothing else sets the Monitor's watch switches. When the window
/// opens, a Sample comes at once.
pub fn set_on_show(on_show: OnShow, cx: &mut App) {
    let sampler = cx.global::<CurrentSampler>().0.clone();
    sampler.update(cx, |sampler, cx| {
        // While a Sample is read, the Monitor keeps the change until it is
        // done, so this never waits for one.
        if on_show != sampler.on_show {
            let opens = sampler.on_show == OnShow::Closed;
            sampler.on_show = on_show;
            sampler.monitor.lock().watch(on_show.watches());
            if opens {
                sampler.sample_now(cx);
            }
        }
    });
}

/// What Samples read for now, for a test of what sets it.
#[cfg(test)]
pub fn on_show(cx: &App) -> OnShow {
    cx.global::<CurrentSampler>().0.read(cx).on_show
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
    fn new(monitor: Monitor<MacPlatform>, cx: &mut Context<Self>) -> Self {
        let monitor = SharedMonitor::new(monitor);
        let settings = settings::get(cx);
        let update_rate = settings.update_rate;
        let looks_up_host_names = settings.look_up_host_names;
        monitor.lock().look_up_host_names(looks_up_host_names);
        let mut recorder = Recorder::default();
        recorder.set(settings.record_samples);
        let recorder = Arc::new(Mutex::new(recorder));
        Self {
            taking_sample: true,
            _sampling: Self::keep_sampling(monitor.clone(), recorder.clone(), cx),
            monitor,
            recorder,
            update_rate,
            on_show: OnShow::default(),
            looks_up_host_names,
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
        if let Some(mut history) = self.monitor.lock().history()
            && let Err(error) = history.save_minute_in_progress()
        {
            eprintln!("ChiBeChi could not save the last minute to History: {error}");
        }
    }

    /// Takes a Sample at once and goes on from there. A Sample that is being
    /// taken now will do: with so little time between two of them, the second
    /// could not measure the CPU load.
    fn sample_now(&mut self, cx: &mut Context<Self>) {
        if !self.taking_sample {
            self.taking_sample = true;
            // Dropping the old task stops its loop.
            self._sampling = Self::keep_sampling(self.monitor.clone(), self.recorder.clone(), cx);
        }
    }

    /// Takes a Sample now and then one at each whole
    /// [`OnShow::sample_interval`] from now ([`SampleTimes`]), until the task
    /// is dropped. This is the only place that sets how often ChiBeChi samples.
    /// Observers hear of each Sample. While no window is visible, gpui draws
    /// nothing, so only the sampling goes on.
    ///
    /// The clock and the timer both stop while the Mac sleeps, so after a wake
    /// the rest of the wait goes on.
    fn keep_sampling(
        monitor: SharedMonitor,
        recorder: Arc<Mutex<Recorder>>,
        cx: &mut Context<Self>,
    ) -> Task<()> {
        cx.spawn(async move |this, cx| {
            let executor = cx.background_executor().clone();
            let mut times = SampleTimes::starting(executor.now());
            let mut reported: Option<HistoryError> = None;
            loop {
                let began = executor.now();
                let sampled = monitor.clone();
                let recorder = recorder.clone();
                let error = executor
                    .spawn(async move {
                        let recording = lock(&recorder).is_on();
                        sampled.take_sample();
                        let (error, sample) = {
                            let monitor = sampled.lock();
                            let sample = recording.then(|| monitor.newest_sample()).flatten();
                            (monitor.history_error().cloned(), sample)
                        };
                        // Saved once the windows can have the Monitor again.
                        if let Some(sample) = sample {
                            lock(&recorder).record(&sample);
                        }
                        error
                    })
                    .await;
                // Report a History failure once, not every second.
                if error != reported {
                    if let Some(error) = &error {
                        eprintln!("ChiBeChi could not save a Sample to History: {error}");
                    }
                    reported = error;
                }
                let interval = this.update(cx, |this, cx| {
                    this.taking_sample = false;
                    cx.notify();
                    this.on_show.sample_interval(this.update_rate)
                });
                let Ok(interval) = interval else {
                    break;
                };
                let ended = executor.now();
                let due = times.next_due(began, ended, interval);
                executor.timer(due.duration_since(ended)).await;
                if this
                    .update(cx, |this, _| this.taking_sample = true)
                    .is_err()
                {
                    break;
                }
            }
        })
    }

    fn settings_changed(&mut self, cx: &mut Context<Self>) {
        let settings = settings::get(cx);
        lock(&self.recorder).set(settings.record_samples);
        if settings.look_up_host_names != self.looks_up_host_names {
            self.looks_up_host_names = settings.look_up_host_names;
            self.monitor
                .lock()
                .look_up_host_names(self.looks_up_host_names);
            // Host names go at once when the user turns them off: observers
            // show the Monitor again without waiting for the next Sample.
            cx.notify();
        }
        let update_rate = settings.update_rate;
        if update_rate != self.update_rate {
            self.update_rate = update_rate;
            self.sample_now(cx);
        }
    }
}

/// Record mode's Sample file. A panic while saving leaves it usable.
fn lock(recorder: &Mutex<Recorder>) -> MutexGuard<'_, Recorder> {
    recorder.lock().unwrap_or_else(PoisonError::into_inner)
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
