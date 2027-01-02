//! Settings: the choices the user makes in the settings window and on the
//! pages.

use std::fmt;
use std::io::{self, Read, Write};
use std::time::Duration;

use serde::{Deserialize, Serialize};

/// The choices the user makes in the settings window, on the pages and on
/// the onboarding screen.
///
/// A settings file holds them as JSON. Every setting is optional in a file:
/// a missing one reads as its default, so a file saved by an older version
/// stays readable when later versions add settings.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// How often ChiBeChi takes a Sample and redraws its window. While the
    /// main window is closed, it takes them less often
    /// ([`CLOSED_INTERVAL`](crate::CLOSED_INTERVAL)).
    pub update_rate: UpdateRate,
    /// Whether ChiBeChi asks GitHub Releases once a day for a newer version.
    pub check_for_new_versions: bool,
    /// Whether ChiBeChi starts, with no window, when the user logs in, so
    /// History starts recording then.
    pub open_at_login: bool,
    /// Whether the Processes page hides System Processes. Off by default, so
    /// the list is complete.
    pub processes_page_hides_system_processes: bool,
    /// Record mode, a developer setting: whether ChiBeChi saves every live
    /// Sample to a Sample file, so a real slowdown can become test data.
    pub record_samples: bool,
    /// Whether the Ports page hides the ports of System Processes. On by
    /// default, so the ports the user's own Apps opened stand out; a chip
    /// says how many are hidden.
    pub ports_page_hides_system_processes: bool,
    /// Whether Connections show the host names of their remote addresses,
    /// which needs a DNS query for each address. Off by default: while it is
    /// off, ChiBeChi sends no DNS queries.
    pub look_up_host_names: bool,
    /// Whether the user has answered the onboarding screen of the first
    /// launch, with Install Helper or Not now. A file saved before ChiBeChi
    /// had that screen reads as not answered, so the screen shows once.
    pub onboarding_seen: bool,
    /// Whether ChiBeChi looks light or dark. By default it follows the Mac.
    pub appearance: Appearance,
    /// How many Processes the top lists show. One choice for the lists of
    /// every resource; the Overview keeps the default.
    pub top_list_length: TopListLength,
    /// The icon ChiBeChi has while it runs.
    pub dock_icon: DockIcon,
    /// The colors of the Levels, everywhere ChiBeChi shows one.
    pub level_colors: LevelColors,
    /// How the Level colors fill a chart.
    pub chart_fill: ChartFill,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            update_rate: UpdateRate::default(),
            check_for_new_versions: true,
            open_at_login: false,
            processes_page_hides_system_processes: false,
            record_samples: false,
            ports_page_hides_system_processes: true,
            look_up_host_names: false,
            onboarding_seen: false,
            appearance: Appearance::default(),
            top_list_length: TopListLength::default(),
            dock_icon: DockIcon::default(),
            level_colors: LevelColors::default(),
            chart_fill: ChartFill::default(),
        }
    }
}

/// How often ChiBeChi takes a Sample and redraws its window.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UpdateRate {
    HalfSecond,
    #[default]
    OneSecond,
    TwoSeconds,
    FiveSeconds,
}

impl UpdateRate {
    /// Every rate the settings window offers, fastest first.
    pub const ALL: [UpdateRate; 4] = [
        UpdateRate::HalfSecond,
        UpdateRate::OneSecond,
        UpdateRate::TwoSeconds,
        UpdateRate::FiveSeconds,
    ];

    /// The time from one Sample to the next.
    pub fn interval(self) -> Duration {
        match self {
            UpdateRate::HalfSecond => Duration::from_millis(500),
            UpdateRate::OneSecond => Duration::from_secs(1),
            UpdateRate::TwoSeconds => Duration::from_secs(2),
            UpdateRate::FiveSeconds => Duration::from_secs(5),
        }
    }
}

impl fmt::Display for UpdateRate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            UpdateRate::HalfSecond => "Every 0.5 seconds",
            UpdateRate::OneSecond => "Every 1 second",
            UpdateRate::TwoSeconds => "Every 2 seconds",
            UpdateRate::FiveSeconds => "Every 5 seconds",
        })
    }
}

/// Whether ChiBeChi's windows are light or dark. It covers ChiBeChi only, never
/// the Mac's own setting.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Appearance {
    /// As the Mac is, also when the Mac changes.
    #[default]
    System,
    Light,
    Dark,
}

impl Appearance {
    /// Every appearance the settings window offers, in its order.
    pub const ALL: [Appearance; 3] = [Appearance::System, Appearance::Light, Appearance::Dark];
}

impl fmt::Display for Appearance {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Appearance::System => "System",
            Appearance::Light => "Light",
            Appearance::Dark => "Dark",
        })
    }
}

/// ChiBeChi's own icon in the Dock and the app switcher while it runs. While
/// it does not, macOS shows the icon in its bundle, which is always
/// [`DockIcon::Che`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DockIcon {
    /// The Persian letter che, the first of ChiBeChi's name.
    #[default]
    Che,
    /// A question mark that is also a gauge.
    What,
    /// A small Mac that looks around.
    Curious,
}

impl DockIcon {
    /// Every icon the settings window offers, in its order.
    pub const ALL: [DockIcon; 3] = [DockIcon::Che, DockIcon::What, DockIcon::Curious];
}

impl fmt::Display for DockIcon {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            DockIcon::Che => "Che",
            DockIcon::What => "What?",
            DockIcon::Curious => "Curious",
        })
    }
}

/// The colors of the three Levels. The app has the colors themselves; each
/// Level keeps its name and pattern with all of them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LevelColors {
    /// Quiet tints of teal, yellow and orange.
    #[default]
    Classic,
    /// The colors of Classic at full strength.
    Bold,
    TrafficLight,
    Neon,
    Sunset,
    Candy,
}

impl LevelColors {
    /// Every set of colors the settings window offers, in its order.
    pub const ALL: [LevelColors; 6] = [
        LevelColors::Classic,
        LevelColors::Bold,
        LevelColors::TrafficLight,
        LevelColors::Neon,
        LevelColors::Sunset,
        LevelColors::Candy,
    ];
}

impl fmt::Display for LevelColors {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            LevelColors::Classic => "Classic",
            LevelColors::Bold => "Bold",
            LevelColors::TrafficLight => "Traffic light",
            LevelColors::Neon => "Neon",
            LevelColors::Sunset => "Sunset",
            LevelColors::Candy => "Candy",
        })
    }
}

/// How the Level colors fill a chart. The strip beside the chart shows them
/// with every choice.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChartFill {
    /// Not at all. It is the default and costs the least CPU time.
    #[default]
    StripOnly,
    /// Each Level's values, over the full width of the chart.
    Bands,
    /// The area under the line.
    UnderLine,
    /// Faint bands, and the area under the line.
    BandsAndUnderLine,
}

impl ChartFill {
    /// Every fill the settings window offers, in its order.
    pub const ALL: [ChartFill; 4] = [
        ChartFill::StripOnly,
        ChartFill::Bands,
        ChartFill::UnderLine,
        ChartFill::BandsAndUnderLine,
    ];
}

impl fmt::Display for ChartFill {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            ChartFill::StripOnly => "Strip only",
            ChartFill::Bands => "Bands",
            ChartFill::UnderLine => "Under the line",
            ChartFill::BandsAndUnderLine => "Bands and under the line",
        })
    }
}

/// How many Processes a top list shows at most. A longer list costs more CPU
/// time, because it is drawn again at each Sample, so the shortest is the
/// default.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TopListLength {
    #[default]
    Five,
    Ten,
    /// As many as History saves for each resource of a minute. A longer list
    /// would miss Processes for a past moment.
    Twenty,
}

impl TopListLength {
    /// Every length a top list offers, shortest first.
    pub const ALL: [TopListLength; 3] = [
        TopListLength::Five,
        TopListLength::Ten,
        TopListLength::Twenty,
    ];

    /// The number of Processes.
    pub fn rows(self) -> usize {
        match self {
            TopListLength::Five => 5,
            TopListLength::Ten => 10,
            TopListLength::Twenty => 20,
        }
    }
}

impl fmt::Display for TopListLength {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.rows().fmt(f)
    }
}

/// Reads a settings file. A setting missing from the file reads as its default.
pub fn read_settings_file(reader: impl Read) -> io::Result<Settings> {
    Ok(serde_json::from_reader(reader)?)
}

/// Writes a settings file.
pub fn write_settings_file(writer: impl Write, settings: &Settings) -> io::Result<()> {
    Ok(serde_json::to_writer_pretty(writer, settings)?)
}
