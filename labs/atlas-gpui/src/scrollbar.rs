use gpui::{prelude::*, *};
use std::{cell::Cell, ops::Range, rc::Rc};

#[derive(Clone)]
pub(super) struct Bar {
    handle: UniformListScrollHandle,
    drag: Rc<Cell<Option<Drag>>>,
}

#[derive(Clone, Copy)]
struct Drag {
    start: f32,
    ratio: f32,
    max: f32,
}

impl Bar {
    pub fn new(handle: UniformListScrollHandle) -> Self {
        Self {
            handle,
            drag: Default::default(),
        }
    }

    fn jump(&self, y: Pixels, cx: &mut App) {
        if let Some(drag) = self.drag.get() {
            let position = ((f32::from(y) - drag.start) * drag.ratio).clamp(0., drag.max);
            self.handle
                .0
                .borrow()
                .base_handle
                .set_offset(point(px(0.), px(-position)));
            cx.refresh_windows();
        }
    }

    pub fn mouse_move(&self, event: &MouseMoveEvent, cx: &mut App) {
        if event.pressed_button == Some(MouseButton::Left) {
            self.jump(event.position.y, cx);
        } else {
            self.drag.set(None);
        }
    }
}

impl UniformListDecoration for Bar {
    fn compute(
        &self,
        _: Range<usize>,
        bounds: Bounds<Pixels>,
        offset: Point<Pixels>,
        height: Pixels,
        count: usize,
        _: &mut Window,
        _: &mut App,
    ) -> AnyElement {
        let visible = f32::from(bounds.size.height);
        let total = f32::from(height) * count as f32;
        if visible >= total || visible < 32. {
            return div().into_any_element();
        }
        let thumb = (visible * visible / total).max(27.);
        let ratio = (total - visible) / (visible - thumb);
        let y = -f32::from(offset.y) / ratio;
        let bar = self.clone();
        let top = f32::from(bounds.top() - offset.y);
        // The decoration's coordinate origin scrolls with the contents.
        div()
            .w_full()
            .h_full()
            .relative()
            .child(
                div()
                    .id("scroll-bar")
                    .absolute()
                    .right_0()
                    .top(-offset.y)
                    .h_full()
                    .w(px(11.))
                    .cursor_pointer()
                    .on_mouse_down(MouseButton::Left, move |event, _, cx| {
                        let click = f32::from(event.position.y) - top - y;
                        let grip = if (0.0..thumb).contains(&click) {
                            click
                        } else {
                            thumb * 0.5
                        };
                        bar.drag.set(Some(Drag {
                            start: top + grip,
                            ratio,
                            max: total - visible,
                        }));
                        bar.jump(event.position.y, cx);
                        cx.stop_propagation();
                    })
                    .child(
                        div()
                            .absolute()
                            .right_0()
                            .top(px(y))
                            .w(px(5.))
                            .h(px(thumb))
                            .bg(rgb(0xb9caca))
                            .rounded(px(3.)),
                    ),
            )
            .into_any_element()
    }
}
