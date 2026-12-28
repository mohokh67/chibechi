//! Parts of a window that look the same from one Sample to the next, such as
//! the sidebar. gpui draws the whole window again for each Sample; a [`Still`]
//! keeps what it drew before and is drawn again only when its content changes.

use gpui::{
    AnyElement, AnyView, Context, Entity, IntoElement, ParentElement, Render, StyleRefinement,
    Window, div,
};
use gpui_component::StyledExt;

/// How a [`Still`] draws its content.
type Draw<T> = Box<dyn Fn(&T, &mut Context<Still<T>>) -> AnyElement>;

/// A part of a window with everything it shows in `content`, so a change of
/// what it shows is always a change of `content`.
pub struct Still<T> {
    content: T,
    draw: Draw<T>,
}

impl<T: PartialEq + 'static> Still<T> {
    /// `draw` must show nothing that is not in the content, except the theme:
    /// gpui draws every part again when the theme, the size of the window or
    /// the keyboard focus changes. What it draws fills the part.
    pub fn new(content: T, draw: impl Fn(&T, &mut Context<Self>) -> AnyElement + 'static) -> Self {
        Self {
            content,
            draw: Box::new(draw),
        }
    }

    /// Shows `content` from the next frame on. Call it before that frame
    /// starts, not while the window draws.
    pub fn show(&mut self, content: T, cx: &mut Context<Self>) {
        if content != self.content {
            self.content = content;
            cx.notify();
        }
    }
}

impl<T: 'static> Render for Still<T> {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        (self.draw)(&self.content, cx)
    }
}

/// Places `part` in a box with `style`, which must give its size: gpui does not
/// measure a part that it does not draw.
pub fn place<T: 'static>(
    part: &Entity<Still<T>>,
    style: StyleRefinement,
    window: &Window,
) -> AnyElement {
    // gpui leaves a part that it does not draw again out of what it tells
    // VoiceOver, so while a screen reader is on, every part is drawn.
    if window.is_a11y_active() {
        return div()
            .refine_style(&style)
            .child(part.clone())
            .into_any_element();
    }
    AnyView::from(part.clone()).cached(style).into_any_element()
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use gpui::{AppContext, Styled, TestAppContext, VisualTestContext, px};

    use super::*;

    /// A window with one part.
    struct Host {
        part: Entity<Still<&'static str>>,
    }

    impl Render for Host {
        fn render(&mut self, window: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let style = StyleRefinement::default().w(px(100.)).h(px(20.));
            div().size_full().child(place(&self.part, style, window))
        }
    }

    /// Every text the part drew, oldest first.
    type Drawn = Rc<RefCell<Vec<&'static str>>>;

    fn open(cx: &mut TestAppContext) -> (Entity<Host>, Drawn, &mut VisualTestContext) {
        let drawn = Drawn::default();
        let log = drawn.clone();
        let (host, cx) = cx.add_window_view(|_, cx| Host {
            part: cx.new(|_| {
                Still::new("Limited Mode", move |text, _| {
                    log.borrow_mut().push(*text);
                    div().size_full().child(*text).into_any_element()
                })
            }),
        });
        cx.run_until_parked();
        drawn.borrow_mut().clear();
        (host, drawn, cx)
    }

    #[gpui::test]
    fn a_part_with_the_same_content_is_not_drawn_again_with_its_window(cx: &mut TestAppContext) {
        let (host, drawn, cx) = open(cx);

        for _ in 0..3 {
            host.update(cx, |host, cx| {
                host.part
                    .update(cx, |part, cx| part.show("Limited Mode", cx));
                cx.notify();
            });
            cx.run_until_parked();
        }

        assert!(drawn.borrow().is_empty());
    }

    #[gpui::test]
    fn a_part_with_new_content_shows_it_in_the_next_frame(cx: &mut TestAppContext) {
        let (host, drawn, cx) = open(cx);

        for text in ["Full data", "Limited Mode"] {
            // As after a Sample that changes nothing else in the window.
            host.update(cx, |host, cx| {
                host.part.update(cx, |part, cx| part.show(text, cx));
            });
            cx.run_until_parked();
        }

        assert_eq!(*drawn.borrow(), ["Full data", "Limited Mode"]);
    }

    #[gpui::test]
    fn a_part_is_drawn_again_when_the_whole_window_is(cx: &mut TestAppContext) {
        let (_host, drawn, cx) = open(cx);

        // What a new theme and a moved focus do.
        cx.update(|window, _| window.refresh());
        cx.run_until_parked();

        assert_eq!(*drawn.borrow(), ["Limited Mode"]);
    }

    #[gpui::test]
    fn a_part_is_drawn_each_time_while_a_screen_reader_is_on(cx: &mut TestAppContext) {
        let (host, drawn, cx) = open(cx);
        cx.simulate_accessibility_activation();
        drawn.borrow_mut().clear();

        host.update(cx, |_, cx| cx.notify());
        cx.run_until_parked();

        assert_eq!(*drawn.borrow(), ["Limited Mode"]);
    }
}
