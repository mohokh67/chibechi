//! The icon of an App next to its name or the name of one of its Processes:
//! the one piece every page uses. An icon is only a help for the eye: the name
//! next to it says the same, so a screen reader hears nothing of the icon.
//!
//! Each icon is read once, on a background thread, the first time it is
//! drawn, and kept by the App's bundle path. A blank of the same size stands
//! in for it until then, and for good when there is no App or its bundle is
//! gone, so a name never moves.

use std::mem;
use std::sync::Arc;

use chibechi::platform::app_icon::{self, ICON_PIXELS, ICON_POINTS, IconPixels};
use gpui::{
    AnyElement, App, AppContext, Context, Corners, Div, Entity, Global, IntoElement, ParentElement,
    RenderImage, Styled, canvas, div, px, swap_rgba_pa_to_bgra,
};
use gpui_component::h_flex;
use image::{Frame, RgbaImage};
use rustc_hash::FxHashMap;

/// The most icons kept. A Mac runs a few hundred Apps at most, and an icon
/// takes 4 KB.
const MAX_ICONS: usize = 512;

/// How many icons are read before the windows show them. A first read takes
/// up to 60 ms, so a page full of new Apps fills in steps, and each step
/// costs one draw.
const READ_TOGETHER: usize = 8;

/// `name`, cut when it is too long, after the icon of the App in
/// `app_bundle`: the App it names, or the App of the Process it names. With
/// no App a blank keeps the names of a list in one line.
pub fn named(app_bundle: Option<&str>, name: impl IntoElement) -> Div {
    h_flex()
        .min_w_0()
        .gap_1p5()
        .child(icon(app_bundle))
        .child(div().min_w_0().truncate().child(name))
}

/// The icon of the App that a title names, or whose Process it names. With no
/// App there is no blank: a title is not in a list, so a blank would only be
/// a gap.
pub fn for_title(app_bundle: Option<&str>) -> Option<AnyElement> {
    app_bundle.map(|app_bundle| icon(Some(app_bundle)).into_any_element())
}

/// The icon of the App in `app_bundle`, or a blank of the same size.
fn icon(app_bundle: Option<&str>) -> impl IntoElement + use<> {
    let app_bundle = app_bundle.map(str::to_owned);
    canvas(
        move |_, _, cx| {
            let icons = cx.try_global::<CurrentIcons>()?.0.clone();
            icons.update(cx, |icons, cx| icons.get(&app_bundle?, cx))
        },
        |bounds, image, window, _| {
            if let Some(image) = image
                && let Err(error) =
                    window.paint_image(bounds, bounds, Corners::default(), image, 0, false)
            {
                eprintln!("ChiBeChi could not draw an App icon: {error}");
            }
        },
    )
    .flex_none()
    .size(px(ICON_POINTS as f32))
}

/// Reads the icon of the App in a bundle path, or gives `None` when it has
/// none. It can be slow.
type Read = Arc<dyn Fn(&str) -> Option<IconPixels> + Send + Sync>;

/// Makes the icons usable. Until then every icon is a blank.
pub fn init(cx: &mut App) {
    init_with(Arc::new(app_icon::read), cx);
}

fn init_with(read: Read, cx: &mut App) {
    let icons = cx.new(|_| Icons {
        read,
        kept: FxHashMap::default(),
        wanted: Vec::new(),
        reading: false,
        draws: 0,
    });
    cx.set_global(CurrentIcons(icons));
}

struct CurrentIcons(Entity<Icons>);

impl Global for CurrentIcons {}

/// The icons read so far. A window that drew one draws again when new ones
/// are read, because gpui follows what each window reads.
struct Icons {
    read: Read,
    /// By the App's bundle path.
    kept: FxHashMap<String, Icon>,
    /// The bundle paths to read next.
    wanted: Vec<String>,
    /// Whether a task reads the wanted icons now.
    reading: bool,
    /// How many times an icon was drawn, to tell which was drawn last.
    draws: u64,
}

struct Icon {
    /// `None` until it is read, and for good when it could not be. gpui
    /// uploads an image once for each window, by its ID.
    image: Option<Arc<RenderImage>>,
    /// What [`Icons::draws`] was when it was last drawn.
    drawn: u64,
}

impl Icons {
    /// The icon of the App in `app_bundle`, if it is read by now. The first
    /// time it is asked for, it is read in the background.
    fn get(&mut self, app_bundle: &str, cx: &mut Context<Self>) -> Option<Arc<RenderImage>> {
        self.draws += 1;
        if let Some(icon) = self.kept.get_mut(app_bundle) {
            icon.drawn = self.draws;
            return icon.image.clone();
        }
        if self.kept.len() >= MAX_ICONS {
            self.forget_one();
        }
        self.kept.insert(
            app_bundle.to_owned(),
            Icon {
                image: None,
                drawn: self.draws,
            },
        );
        self.wanted.push(app_bundle.to_owned());
        if !self.reading {
            self.reading = true;
            self.read_wanted(cx);
        }
        None
    }

    /// Forgets the icon that was drawn the longest ago.
    fn forget_one(&mut self) {
        let oldest = self
            .kept
            .iter()
            .min_by_key(|(_, icon)| icon.drawn)
            .map(|(app_bundle, _)| app_bundle.clone());
        if let Some(oldest) = oldest {
            self.kept.remove(&oldest);
        }
    }

    /// Reads every wanted icon on one background thread at a time, in small
    /// groups, and tells the windows after each group.
    fn read_wanted(&self, cx: &mut Context<Self>) {
        let read = self.read.clone();
        cx.spawn(async move |this, cx| {
            // An error means that ChiBeChi quits.
            while let Ok(Some(group)) = this.update(cx, |this, _| this.next_group()) {
                let read = read.clone();
                let images = cx
                    .background_executor()
                    .spawn(async move {
                        group
                            .into_iter()
                            .map(|app_bundle| (read(&app_bundle).and_then(image), app_bundle))
                            .collect::<Vec<_>>()
                    })
                    .await;
                let kept = this.update(cx, |this, cx| {
                    for (image, app_bundle) in images {
                        if let Some(icon) = this.kept.get_mut(&app_bundle) {
                            icon.image = image;
                        }
                    }
                    cx.notify();
                });
                if kept.is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    /// Takes the next wanted icons, or stops the reading when there are none.
    fn next_group(&mut self) -> Option<Vec<String>> {
        let rest = self.wanted.split_off(self.wanted.len().min(READ_TOGETHER));
        let group = mem::replace(&mut self.wanted, rest);
        self.reading = !group.is_empty();
        self.reading.then_some(group)
    }
}

/// `pixels` as gpui draws them: blue first, and colors not multiplied by the
/// alpha.
fn image(IconPixels(mut pixels): IconPixels) -> Option<Arc<RenderImage>> {
    for pixel in pixels.as_chunks_mut::<4>().0 {
        swap_rgba_pa_to_bgra(pixel);
    }
    let image = RgbaImage::from_raw(ICON_PIXELS, ICON_PIXELS, pixels)?;
    Some(Arc::new(RenderImage::new([Frame::new(image)])))
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::rc::Rc;
    use std::sync::Mutex;

    use gpui::{InteractiveElement, Render, TestAppContext, VisualTestContext, Window};

    use super::*;

    const SAFARI: &str = "/Applications/Safari.app";
    const GONE: &str = "/Applications/Gone.app";

    /// The bundle paths whose icons were read, in order.
    type Reads = Arc<Mutex<Vec<String>>>;

    /// Starts the icons with a reader that finds every App but [`GONE`].
    fn start(cx: &mut TestAppContext) -> Reads {
        let reads = Reads::default();
        let log = reads.clone();
        let read = move |app_bundle: &str| {
            log.lock().unwrap().push(app_bundle.to_owned());
            let pixels = vec![255; (ICON_PIXELS * ICON_PIXELS * 4) as usize];
            (app_bundle != GONE).then_some(IconPixels(pixels))
        };
        cx.update(|cx| init_with(Arc::new(read), cx));
        reads
    }

    /// What is kept for the App in `app_bundle`: `None` when nothing is, else
    /// whether there is an image.
    fn kept(cx: &mut TestAppContext, app_bundle: &str) -> Option<bool> {
        cx.update(|cx| {
            let icons = cx.global::<CurrentIcons>().0.read(cx);
            icons.kept.get(app_bundle).map(|icon| icon.image.is_some())
        })
    }

    /// A window with one name under the other, each with the icon of its App.
    struct Names {
        app_bundles: Vec<Option<&'static str>>,
        draws: Rc<Cell<usize>>,
    }

    impl Render for Names {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            self.draws.set(self.draws.get() + 1);
            div()
                .size_full()
                .children(self.app_bundles.iter().map(|app_bundle| {
                    let name = div()
                        .debug_selector(|| format!("{app_bundle:?}"))
                        .child("Name");
                    named(*app_bundle, name)
                }))
        }
    }

    /// Opens a window that first shows no name, then one for each of
    /// `app_bundles`. The count is how often it was drawn since then.
    fn show<'a>(
        cx: &'a mut TestAppContext,
        app_bundles: Vec<Option<&'static str>>,
    ) -> (Rc<Cell<usize>>, &'a mut VisualTestContext) {
        let draws = Rc::new(Cell::new(0));
        let counter = draws.clone();
        let (names, cx) = cx.add_window_view(|_, _| Names {
            app_bundles: Vec::new(),
            draws: counter,
        });
        cx.run_until_parked();
        draws.set(0);
        names.update(cx, |names, cx| {
            names.app_bundles = app_bundles;
            cx.notify();
        });
        cx.run_until_parked();
        (draws, cx)
    }

    #[gpui::test]
    fn an_icon_is_read_once_for_all_its_rows_and_draws(cx: &mut TestAppContext) {
        let reads = start(cx);
        let (draws, cx) = show(cx, vec![Some(SAFARI), Some(SAFARI), None]);

        for _ in 0..3 {
            cx.update(|window, _| window.refresh());
            cx.run_until_parked();
        }

        assert_eq!(*reads.lock().unwrap(), [SAFARI]);
        // With the blank, again once the icon is there, and the three above.
        assert_eq!(draws.get(), 5);
        assert_eq!(kept(cx, SAFARI), Some(true));
    }

    #[gpui::test]
    fn a_name_stays_in_its_line_with_an_icon_a_blank_or_no_app(cx: &mut TestAppContext) {
        let reads = start(cx);
        let (_, cx) = show(cx, vec![Some(SAFARI), Some(GONE), None]);
        cx.update(|window, _| window.refresh());
        cx.run_until_parked();

        let left = [Some(SAFARI), Some(GONE), None].map(|app_bundle| {
            let selector: &'static str = format!("{app_bundle:?}").leak();
            cx.debug_bounds(selector).unwrap().left()
        });

        assert!(left[0] > px(ICON_POINTS as f32), "{left:?}");
        assert_eq!(left, [left[0]; 3]);
        // The App that is gone keeps its blank and is not read again.
        assert_eq!(kept(cx, GONE), Some(false));
        assert_eq!(*reads.lock().unwrap(), [SAFARI, GONE]);
    }

    #[gpui::test]
    fn the_icon_drawn_the_longest_ago_goes_first_at_the_limit(cx: &mut TestAppContext) {
        let reads = start(cx);
        let get = |cx: &mut TestAppContext, index: usize| {
            cx.update(|cx| {
                let icons = cx.global::<CurrentIcons>().0.clone();
                icons.update(cx, |icons, cx| icons.get(&index.to_string(), cx));
            });
        };
        for index in 0..MAX_ICONS {
            get(cx, index);
        }
        cx.run_until_parked();

        // Drawn again, so App 1 is now the one drawn the longest ago.
        get(cx, 0);
        get(cx, MAX_ICONS);
        cx.run_until_parked();

        assert_eq!(kept(cx, "0"), Some(true));
        assert_eq!(kept(cx, "1"), None);
        assert_eq!(kept(cx, &MAX_ICONS.to_string()), Some(true));
        assert_eq!(reads.lock().unwrap().len(), MAX_ICONS + 1);
    }

    #[test]
    fn an_image_has_the_colors_gpui_draws() {
        // Half-clear red, multiplied by its alpha.
        let pixels = [128, 0, 0, 128].repeat((ICON_PIXELS * ICON_PIXELS) as usize);

        let image = image(IconPixels(pixels)).unwrap();

        // gpui rounds down, so full red can come out as 254.
        let [blue, green, red, alpha] = image.as_bytes(0).unwrap()[..4] else {
            panic!("no pixels");
        };
        assert_eq!((blue, green, alpha), (0, 0, 128));
        assert!(red >= 254, "{red}");
    }
}
