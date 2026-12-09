use crate::interactive::{TouchId, TouchPhase};
use crate::{App, DispatchPhase, GlobalElementId, Hitbox, Interactivity, TouchEvent, Window};
use gpui_util::collections::FxHashMap;
use std::mem;

impl crate::interactive::MouseEvent for crate::interactive::TouchEvent {}

pub(crate) type TouchListener = Box<dyn Fn(&TouchEvent, &mut Window, &mut App) + 'static>;
pub(crate) type TouchListeners = crate::fast::interactivity::LazyVec<TouchListener>;

#[derive(Default)]
pub(crate) struct TouchRoutes {
    routes: FxHashMap<TouchId, TouchRoute>,
}

#[derive(Clone, Debug, PartialEq)]
enum TouchRoute {
    Deciding,
    Gestures,
    Claimed(GlobalElementId),
}

impl TouchRoutes {
    fn decide(&mut self, touch: TouchId, decided: TouchRoute) {
        if let Some(route @ TouchRoute::Deciding) = self.routes.get_mut(&touch) {
            *route = decided;
        }
    }
}

pub(crate) fn register_listener(
    listeners: &mut TouchListeners,
    listener: impl Fn(&TouchEvent, &mut Window, &mut App) + 'static,
) {
    crate::fast::interactivity::LazyVec::push(listeners, Box::new(listener));
}

pub(crate) fn register_interactivity_listener(
    interactivity: &mut Interactivity,
    listener: impl Fn(&TouchEvent, &mut Window, &mut App) + 'static,
) {
    register_listener(&mut interactivity.touch_listeners, listener);
}

pub(crate) fn has_listeners(listeners: &TouchListeners) -> bool {
    !listeners.is_empty()
}

pub(crate) fn paint_listeners(
    interactivity: &mut Interactivity,
    global_id: Option<&GlobalElementId>,
    hitbox: &Hitbox,
    window: &mut Window,
) {
    // Bubble order lets the deepest element decide before an ancestor.
    let handles_gestures = !interactivity.click_listeners.is_empty()
        || !interactivity.aux_click_listeners.is_empty()
        || !interactivity.mouse_down_listeners.is_empty()
        || !interactivity.mouse_up_listeners.is_empty()
        || !interactivity.scroll_listeners.is_empty()
        || interactivity.scroll_offset.is_some()
        || interactivity.drag_listener.is_some();
    let touch_listeners = mem::take(&mut interactivity.touch_listeners);
    if handles_gestures {
        let hitbox = hitbox.clone();
        window.on_mouse_event(move |event: &TouchEvent, phase, window, _| {
            if phase == DispatchPhase::Bubble
                && event.phase == TouchPhase::Started
                && hitbox.is_hovered(window)
            {
                window.leave_touch_to_gestures(event.id);
            }
        });
    } else if let Some(owner) = global_id.filter(|_| !touch_listeners.is_empty()) {
        let (hitbox, owner) = (hitbox.clone(), owner.clone());
        window.on_mouse_event(move |event: &TouchEvent, phase, window, cx| {
            if phase != DispatchPhase::Bubble {
                return;
            }
            if event.phase == TouchPhase::Started && hitbox.is_hovered(window) {
                window.claim_touch(event.id, &owner);
            }
            // A claim keeps routing later phases here even if the element moves.
            if window.touch_owner(event.id) == Some(&owner) {
                for listener in touch_listeners.iter() {
                    listener(event, window, cx);
                }
            }
        });
    }
}

impl Window {
    /// Claims a touch while its [`TouchPhase::Started`] event is dispatched,
    /// unless a deeper element decided first. Later phases reach the owner's
    /// touch listeners and are not converted into mouse, click, scroll, or
    /// long-press events. Returns whether `owner` now owns the touch.
    pub fn claim_touch(&mut self, touch: TouchId, owner: &GlobalElementId) -> bool {
        crate::fast::touch::TouchRoutes::decide(
            &mut self.fast_touch_routes,
            touch,
            TouchRoute::Claimed(owner.clone()),
        );
        self.touch_owner(touch) == Some(owner)
    }

    /// The element that claimed this touch with [`Window::claim_touch`], if any.
    pub fn touch_owner(&self, touch: TouchId) -> Option<&GlobalElementId> {
        match self.fast_touch_routes.routes.get(&touch) {
            Some(TouchRoute::Claimed(owner)) => Some(owner),
            Some(TouchRoute::Deciding | TouchRoute::Gestures) | None => None,
        }
    }

    /// Leaves a touch to gesture recognition (taps, pans, and long presses)
    /// while its [`TouchPhase::Started`] event is dispatched, unless a deeper
    /// element already decided. Custom elements that handle gestures can call
    /// this so an ancestor's `on_touch` does not claim the touch.
    pub fn leave_touch_to_gestures(&mut self, touch: TouchId) {
        crate::fast::touch::TouchRoutes::decide(
            &mut self.fast_touch_routes,
            touch,
            TouchRoute::Gestures,
        );
    }
}

pub(crate) fn dispatch_claimed_touch(
    window: &mut Window,
    event: &TouchEvent,
    cx: &mut App,
) -> bool {
    if event.phase == TouchPhase::Started {
        window
            .fast_touch_routes
            .routes
            .insert(event.id, TouchRoute::Deciding);
        // Hit-test at the touch's position without moving the mouse.
        let mouse_position = mem::replace(&mut window.mouse_position, event.position);
        window.dispatch_mouse_event(event, cx);
        window.mouse_position = mouse_position;
        window
            .fast_touch_routes
            .decide(event.id, TouchRoute::Gestures);
    }

    let claimed = matches!(
        window.fast_touch_routes.routes.get(&event.id),
        Some(TouchRoute::Claimed(_))
    );
    if claimed && event.phase != TouchPhase::Started {
        window.dispatch_mouse_event(event, cx);
    }
    if matches!(event.phase, TouchPhase::Ended | TouchPhase::Cancelled) {
        window.fast_touch_routes.routes.remove(&event.id);
    }
    if claimed && event.phase == TouchPhase::Ended {
        draw_before_touch_release(window, cx);
    }
    claimed
}

pub(crate) fn draw_before_touch_release(window: &mut Window, cx: &mut App) {
    // Platforms may inspect the input handler before another frame is drawn.
    if window.invalidator.is_dirty() {
        window.draw(cx).clear(cx);
    }
}

#[cfg(test)]
mod tests {
    use std::{cell::RefCell, rc::Rc};

    use crate::{
        AppContext, Context, InputEvent, InteractiveElement, IntoElement, ParentElement, Render,
        StatefulInteractiveElement, Styled, TestAppContext, TouchEvent, TouchId, TouchPhase,
        Window, div, point, px,
    };

    struct TouchProbe {
        seen: Rc<RefCell<Vec<String>>>,
        with_click: bool,
    }

    impl Render for TouchProbe {
        fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            let (touches, clicks) = (self.seen.clone(), self.seen.clone());
            let probe = div()
                .id("probe")
                .w(px(50.))
                .h(px(50.))
                .on_touch(move |event, _, _| {
                    touches.borrow_mut().push(format!("{:?}", event.phase))
                });
            div().size_full().child(if self.with_click {
                probe.on_click(move |_, _, _| clicks.borrow_mut().push("click".into()))
            } else {
                probe
            })
        }
    }

    #[crate::test]
    fn on_touch_claims_touches_unless_the_element_also_clicks(cx: &mut TestAppContext) {
        let touch = |phase, x: f32| {
            TouchEvent {
                id: TouchId(1),
                phase,
                position: point(px(x), px(10.)),
                predicted_position: None,
                force: None,
            }
            .to_platform_input()
        };
        let rows: [(&str, bool, f32, &[&str]); 3] = [
            ("tap on_touch element", false, 10., &["Started", "Ended"]),
            ("tap beside it", false, 75., &[]),
            (
                "on_click on the same element keeps the tap",
                true,
                10.,
                &["click"],
            ),
        ];
        for (name, with_click, x, expected) in rows {
            let seen = Rc::new(RefCell::new(Vec::new()));
            let window = cx.add_window({
                let seen = seen.clone();
                move |_, _| TouchProbe { seen, with_click }
            });
            for phase in [TouchPhase::Started, TouchPhase::Ended] {
                cx.update_window(window.into(), |_, window, cx| {
                    window.dispatch_event(touch(phase, x), cx);
                    window.draw(cx).clear(cx);
                })
                .unwrap();
            }
            assert_eq!(*seen.borrow(), expected, "{name}");
        }
    }
}
