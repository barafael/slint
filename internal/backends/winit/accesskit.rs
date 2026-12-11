// Copyright © SixtyFPS GmbH <info@slint.dev>
// SPDX-License-Identifier: GPL-3.0-only OR LicenseRef-Slint-Royalty-free-2.0 OR LicenseRef-Slint-Software-3.0

use std::collections::VecDeque;
use std::rc::{Rc, Weak};
use std::sync::{Arc, Mutex};

use accesskit::{ActionRequest, Rect};
use i_slint_core::accessibility::accesskit_tree::{
    AccessKitHost, AccessKitTree, AccessKitUpdateState, DeferredAccessKitAction,
};
use i_slint_core::item_tree::ItemTreeRef;

use super::{CustomEvent, WinitWindowAdapter};
use raw_window_handle::HasWindowHandle;
use winit::event_loop::EventLoopProxy;
use winit::window::{Window, WindowId};

/// The AccessKit adapter connects the given window adapter's accesskit node tree, built by
/// [`AccessKitTree`], with the platform through `accesskit_xplat`.
///
/// For unix it's necessary to inform accesskit about any changes to the position or size of the window, hence
/// the `on_event` function that needs calling.
///
/// Similarly, when the window adapter is informed about a focus change, handle_focus_change must be called.
/// Finally, when a component is destroyed, `unregister_item_tree` must be called, which rebuilds the entire
/// tree at the moment.
///
/// If we wanted to move this to corelib, `on_event` gets replaced with listening to the events sent from the
/// platform adapter to the slint::Window. `handle_focus_change` is already internal to WindowInner, as well
/// as `component_destroyed`. The `WindowInner` would own this `AccessKit`.
pub struct AccessKitAdapter {
    inner: accesskit_xplat::Adapter,
    window_adapter_weak: Weak<WinitWindowAdapter>,
    tree: AccessKitTree,
    update_state: AccessKitUpdateState,
}

impl AccessKitAdapter {
    pub fn new(
        window_adapter_weak: Weak<WinitWindowAdapter>,
        winit_window: &dyn Window,
        proxy: EventLoopProxy,
        event_queue: Arc<Mutex<VecDeque<CustomEvent>>>,
    ) -> Self {
        Self {
            inner: accesskit_xplat::Adapter::with_combined_handler(
                winit_window
                    .window_handle()
                    .expect("a window that was just created has a handle")
                    .as_raw(),
                Arc::new(EventSender { window_id: winit_window.id(), proxy, event_queue }),
            ),
            window_adapter_weak: window_adapter_weak.clone(),
            tree: AccessKitTree::new(
                window_adapter_weak.clone(),
                Rc::new(WinitAccessKitHost { window_adapter_weak }),
            ),
            update_state: Default::default(),
        }
    }

    pub fn process_event(&mut self, window: &dyn Window, event: &winit::event::WindowEvent) {
        match event {
            winit::event::WindowEvent::Focused(is_focused) => {
                self.tree.set_dirty();
                self.invoke_later(|self_cell, _| {
                    self_cell.borrow_mut().rebuild_tree_of_dirty_nodes()
                });
                self.inner.set_focus(*is_focused);
            }
            winit::event::WindowEvent::Moved(_) | winit::event::WindowEvent::SurfaceResized(_) => {
                let outer_position = window.outer_position().unwrap_or_default().cast::<f64>();
                let surface_offset = window.surface_position().cast::<f64>();
                let inner_position =
                    (outer_position.x + surface_offset.x, outer_position.y + surface_offset.y);
                self.inner.set_window_bounds(
                    Rect::from_origin_size(
                        (outer_position.x, outer_position.y),
                        <(f64, f64)>::from(window.outer_size().cast::<f64>()),
                    ),
                    Rect::from_origin_size(
                        inner_position,
                        <(f64, f64)>::from(window.surface_size().cast::<f64>()),
                    ),
                );
            }
            _ => {}
        }
    }

    pub fn process_accesskit_event(
        &mut self,
        window_event: accesskit_xplat::WindowEvent,
    ) -> Option<DeferredAccessKitAction> {
        match window_event {
            accesskit_xplat::WindowEvent::InitialTreeRequested => {
                self.inner.update_if_active(|| self.tree.build_new_tree());
                self.update_state.set_initial_tree_sent();
                None
            }
            accesskit_xplat::WindowEvent::ActionRequested(r) => self.handle_request(r),
            accesskit_xplat::WindowEvent::AccessibilityDeactivated => {
                self.update_state.set_deactivated();
                self.tree.clear_text_state();
                None
            }
        }
    }

    pub fn handle_focus_item_change(&mut self) {
        if !self.update_state.should_send_focus() {
            return;
        }
        self.inner.update_if_active(|| self.tree.focus_update())
    }

    fn handle_request(&self, request: ActionRequest) -> Option<DeferredAccessKitAction> {
        self.tree.handle_request(request)
    }

    pub fn reload_tree(&mut self) {
        if !self.update_state.should_schedule_reload() {
            return;
        }

        self.invoke_later(|self_cell, _| {
            let mut self_ = self_cell.borrow_mut();
            let self_ = &mut *self_;
            if self_.update_state.reload_started() {
                self_.inner.update_if_active(|| self_.tree.build_new_tree())
            }
        });
    }

    pub fn unregister_item_tree(&mut self, component: ItemTreeRef) {
        self.tree.forget_item_tree(component);
        self.reload_tree();
    }

    fn rebuild_tree_of_dirty_nodes(&mut self) {
        if !self.update_state.should_send_dirty_nodes(&self.tree) {
            return;
        }

        self.inner.update_if_active(|| self.tree.rebuild_dirty_nodes())
    }

    fn invoke_later(
        &self,
        callback: impl FnOnce(&std::cell::RefCell<Self>, Weak<WinitWindowAdapter>) + 'static,
    ) {
        let win = self.window_adapter_weak.clone();
        i_slint_core::timers::Timer::single_shot(Default::default(), move || {
            WinitWindowAdapter::with_access_kit_adapter_from_weak_window_adapter(
                win.clone(),
                move |self_cell| callback(self_cell, win),
            );
        });
    }
}

struct WinitAccessKitHost {
    window_adapter_weak: Weak<WinitWindowAdapter>,
}

impl WinitAccessKitHost {
    fn with_adapter_later(&self, callback: impl FnOnce(&mut AccessKitAdapter) + 'static) {
        let win = self.window_adapter_weak.clone();
        i_slint_core::timers::Timer::single_shot(Default::default(), move || {
            WinitWindowAdapter::with_access_kit_adapter_from_weak_window_adapter(
                win,
                |self_cell| callback(&mut self_cell.borrow_mut()),
            );
        })
    }
}

impl AccessKitHost for WinitAccessKitHost {
    fn window_has_focus(&self) -> bool {
        self.window_adapter_weak
            .upgrade()
            .and_then(|window_adapter| window_adapter.winit_window())
            .is_some_and(|winit_window| winit_window.has_focus())
    }

    fn nodes_dirty(&self) {
        self.with_adapter_later(|adapter| adapter.rebuild_tree_of_dirty_nodes());
    }

    fn focus_dirty(&self) {
        self.with_adapter_later(|adapter| adapter.handle_focus_item_change());
    }
}

/// Takes the events of a window's AccessKit adapter, from any thread, to the event loop.
struct EventSender {
    window_id: WindowId,
    proxy: EventLoopProxy,
    event_queue: Arc<Mutex<VecDeque<CustomEvent>>>,
}

impl accesskit_xplat::EventHandler for EventSender {
    fn handle_accesskit_event(&self, event: accesskit_xplat::WindowEvent) {
        self.event_queue.lock().unwrap().push_back(CustomEvent::Accesskit(self.window_id, event));
        self.proxy.wake_up();
    }
}
