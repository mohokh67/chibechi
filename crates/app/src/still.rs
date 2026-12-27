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

    pub fn content(&self) -> &T {
        &self.content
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
