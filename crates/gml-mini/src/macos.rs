use std::sync::atomic::{AtomicBool, Ordering};

use dispatch2::DispatchQueue;
use objc2_app_kit::{NSEvent, NSWindow, NSWindowAnimationBehavior, NSWorkspace};
use objc2_foundation::{
    ns_string, MainThreadMarker, NSNumber, NSPoint, NSPointInRect, NSSize, NSValue,
};
use objc2_quartz_core::{
    CABasicAnimation, CALayer, CAMediaTiming, CAMediaTimingFunction, CATransform3D,
    NSValueCATransform3DAdditions,
};
use tauri::{menu::MenuItem, tray::MouseButtonState, App, Manager, WebviewWindow};

#[derive(Default)]
pub struct MenuClick {
    was_visible: AtomicBool,
}

impl MenuClick {
    pub fn should_toggle(&self, state: MouseButtonState, visible: bool) -> bool {
        match state {
            MouseButtonState::Down => {
                self.was_visible.store(visible, Ordering::Relaxed);
                false
            }
            MouseButtonState::Up => self.was_visible.swap(false, Ordering::Relaxed) == visible,
        }
    }
}

pub fn pressing_icon(window: &WebviewWindow) -> bool {
    if NSEvent::pressedMouseButtons() & 3 == 0 {
        return false;
    }
    let Some(tray) = window.app_handle().tray_by_id(crate::TRAY_ID) else {
        return false;
    };
    tray.with_inner_tray_icon(|tray| {
        let button = tray.ns_status_item()?.button(MainThreadMarker::new()?)?;
        Some(NSPointInRect(
            NSEvent::mouseLocation(),
            button.window()?.frame(),
        ))
    })
    .ok()
    .flatten()
    .unwrap_or(false)
}

pub fn install_shortcuts(app: &App) -> tauri::Result<()> {
    if let Some(menu) = app.menu() {
        if let Some(application) = menu.items()?.first().and_then(|item| item.as_submenu()) {
            let server = MenuItem::with_id(app, "server", "Server…", true, Some("Cmd+Comma"))?;
            application.insert(&server, 1)?;
        }
    }
    Ok(())
}

pub fn highlight(window: &WebviewWindow, active: bool) -> Option<f64> {
    window
        .app_handle()
        .tray_by_id(crate::TRAY_ID)?
        .with_inner_tray_icon(move |tray| {
            let button = tray.ns_status_item()?.button(MainThreadMarker::new()?)?;
            button.highlight(active);
            let frame = button.window()?.frame();
            Some(frame.origin.x + frame.size.width / 2.)
        })
        .ok()?
}

fn opening_transform(size: NSSize, anchor: NSPoint, flipped: bool, icon_x: f64) -> CATransform3D {
    let scale = 0.01;
    let top = if flipped { 0. } else { size.height };
    let x = icon_x.clamp(0., size.width) - anchor.x * size.width;
    let y = top - anchor.y * size.height;
    CATransform3D::new_translation(x * (1. - scale), y * (1. - scale), 0.).scale(scale, scale, 1.)
}

fn animate(layer: &CALayer, icon_x: f64) {
    let fade = CABasicAnimation::animationWithKeyPath(Some(ns_string!("opacity")));
    unsafe { fade.setFromValue(Some(&NSNumber::numberWithDouble(0.))) };
    fade.setDuration(0.12);
    layer.addAnimation_forKey(&fade, Some(ns_string!("mini.fade")));
    if NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceMotion() {
        return;
    }

    let flipped = layer
        .superlayer()
        .is_some_and(|parent| parent.isGeometryFlipped());
    let start = opening_transform(layer.bounds().size, layer.anchorPoint(), flipped, icon_x);
    let expand = CABasicAnimation::animationWithKeyPath(Some(ns_string!("transform")));
    unsafe { expand.setFromValue(Some(&NSValue::valueWithCATransform3D(start))) };
    expand.setDuration(0.26);
    expand.setTimingFunction(Some(&CAMediaTimingFunction::functionWithControlPoints(
        0.18, 0.82, 0.22, 1.,
    )));
    layer.addAnimation_forKey(&expand, Some(ns_string!("mini.expand")));
}

fn prepare_panel(window: &WebviewWindow) -> tauri::Result<()> {
    let icon = highlight(window, true);
    let ptr = window.ns_window()?;
    let panel = unsafe { &*ptr.cast::<NSWindow>() };
    panel.setAnimationBehavior(NSWindowAnimationBehavior::None);
    if let Some(view) = panel.contentView() {
        view.setWantsLayer(true);
        if let Some(layer) = view.layer() {
            let frame = panel.frame();
            let x = icon.map_or(frame.size.width / 2., |x| x - frame.origin.x);
            animate(&layer, x);
        }
    }
    Ok(())
}

pub fn present(window: WebviewWindow) {
    DispatchQueue::main().exec_async(move || {
        crate::report(prepare_panel(&window));
        crate::report(window.show().and_then(|()| window.set_focus()));
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn focus_loss_during_a_menu_click_cannot_reopen_the_panel() {
        let click = MenuClick::default();
        assert!(!click.should_toggle(MouseButtonState::Down, true));
        assert!(!click.should_toggle(MouseButtonState::Up, false));
        assert!(!click.should_toggle(MouseButtonState::Down, false));
        assert!(click.should_toggle(MouseButtonState::Up, false));
        assert!(!click.should_toggle(MouseButtonState::Down, true));
        assert!(click.should_toggle(MouseButtonState::Up, true));
    }

    #[test]
    fn reveal_keeps_the_point_below_the_icon_fixed_even_near_a_screen_edge() {
        let size = NSSize::new(372., 690.);
        for (anchor, flipped, icon_x) in [
            (NSPoint::new(0., 0.), false, 186.),
            (NSPoint::new(0.5, 0.5), false, 354.),
            (NSPoint::new(0.5, 0.5), true, 12.),
        ] {
            let t = opening_transform(size, anchor, flipped, icon_x);
            let x = icon_x - anchor.x * size.width;
            let y = (if flipped { 0. } else { size.height }) - anchor.y * size.height;
            assert!(t.m11 > 0. && t.m11 < 0.02);
            assert_eq!(t.m11, t.m22);
            assert!((x * t.m11 + t.m41 - x).abs() < 1e-8);
            assert!((y * t.m22 + t.m42 - y).abs() < 1e-8);
        }
    }
}
