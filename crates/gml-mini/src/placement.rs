use serde::{Deserialize, Serialize};
use std::fs;
use std::sync::Mutex;
use tauri::{Manager, Monitor, PhysicalPosition, PhysicalSize, WebviewWindow};

pub const WIDTH: f64 = 372.;
pub const HEIGHT: f64 = 690.;
pub const MIN_WIDTH: f64 = 320.;
pub const MIN_HEIGHT: f64 = 430.;
const WIDE_AT: f64 = 620.;

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Placement {
    x: i32,
    y: i32,
    width: f64,
    height: f64,
}

#[derive(Default)]
pub struct History {
    normal: Mutex<Option<Placement>>,
    compact: Mutex<Option<Placement>>,
}

impl Placement {
    fn read(window: &WebviewWindow) -> tauri::Result<Self> {
        let position = window.outer_position()?;
        let size = window
            .inner_size()?
            .to_logical::<f64>(window.scale_factor()?);
        Ok(Self {
            x: position.x,
            y: position.y,
            width: size.width,
            height: size.height,
        })
    }

    fn toggle(self, compact: &mut Option<Self>) -> Self {
        if self.width < WIDE_AT {
            *compact = Some(self);
            Self {
                width: 840.,
                height: self.height.max(860.),
                ..self
            }
        } else {
            compact.take().unwrap_or(Self {
                width: WIDTH,
                height: self.height,
                ..self
            })
        }
    }

    fn fit(
        self,
        origin: PhysicalPosition<i32>,
        area: PhysicalSize<u32>,
        scale: f64,
    ) -> (PhysicalSize<u32>, PhysicalPosition<i32>) {
        let width = ((self.width.max(MIN_WIDTH) * scale).round() as u32).min(area.width);
        let height = ((self.height.max(MIN_HEIGHT) * scale).round() as u32).min(area.height);
        let x = self
            .x
            .clamp(origin.x, origin.x + (area.width - width) as i32);
        let y = self
            .y
            .clamp(origin.y, origin.y + (area.height - height) as i32);
        (
            PhysicalSize::new(width, height),
            PhysicalPosition::new(x, y),
        )
    }

    fn apply(self, window: &WebviewWindow, monitor: &Monitor) -> tauri::Result<()> {
        let work = monitor.work_area();
        let scale = monitor.scale_factor();
        let (size, pos) = self.fit(work.position, work.size, scale);
        if cfg!(target_os = "macos") {
            window.set_size(size.to_logical::<f64>(scale))?;
            return window.set_position(pos.to_logical::<f64>(scale));
        }
        window.set_position(pos)?;
        window.set_size(size)
    }

    #[cfg(any(target_os = "macos", test))]
    fn under_icon(
        center_x: i32,
        bottom: i32,
        work: tauri::PhysicalRect<i32, u32>,
        scale: f64,
        saved: Option<Self>,
    ) -> Self {
        let gap = (8. * scale).round() as i32;
        let left = work.position.x + gap;
        let right = work.position.x + work.size.width as i32 - gap;
        let top = bottom.max(work.position.y) + gap;
        let lower_edge = work.position.y + work.size.height as i32 - gap;
        let width = saved
            .map_or(WIDTH, |s| s.width)
            .min((right - left) as f64 / scale)
            .max(MIN_WIDTH);
        let height = saved
            .map_or(HEIGHT, |s| s.height)
            .min((lower_edge - top) as f64 / scale)
            .max(MIN_HEIGHT);
        let pixels = (width * scale).round() as i32;
        Self {
            x: (center_x - pixels / 2).clamp(left, (right - pixels).max(left)),
            y: top,
            width,
            height,
        }
    }
}

pub fn track(window: &WebviewWindow) -> tauri::Result<()> {
    if window.is_minimized()? || window.is_maximized()? {
        return Ok(());
    }
    let rect = Placement::read(window)?;
    if rect.width > 0. && rect.height > 0. {
        *window.state::<History>().normal.lock().unwrap() = Some(rect);
    }
    Ok(())
}

fn save(window: &WebviewWindow) -> tauri::Result<()> {
    track(window)?;
    let normal = *window.state::<History>().normal.lock().unwrap();
    if let Some(rect) = normal {
        let dir = window.path().app_config_dir()?;
        fs::create_dir_all(&dir)?;
        fs::write(dir.join("window.json"), serde_json::to_vec(&rect)?)?;
    }
    Ok(())
}

pub fn remember(window: &WebviewWindow) {
    if let Err(error) = save(window) {
        eprintln!("Could not save Mini window placement: {error}");
    }
}

#[cfg(target_os = "macos")]
fn menu_bar(
    window: &WebviewWindow,
    saved: Option<Placement>,
) -> tauri::Result<Option<(Placement, Monitor)>> {
    let Some(icon) = window
        .app_handle()
        .tray_by_id(crate::TRAY_ID)
        .and_then(|tray| tray.rect().ok().flatten())
    else {
        return Ok(None);
    };
    let pos = icon.position.to_physical::<i32>(1.);
    let size = icon.size.to_physical::<u32>(1.);
    let center_x = pos.x + size.width as i32 / 2;
    let bottom = pos.y + size.height as i32;
    for monitor in window.available_monitors()? {
        let origin = monitor.position();
        let screen = monitor.size();
        if (origin.x..origin.x + screen.width as i32).contains(&center_x)
            && (origin.y..origin.y + screen.height as i32).contains(&(bottom - 1))
        {
            let rect = Placement::under_icon(
                center_x,
                bottom,
                *monitor.work_area(),
                monitor.scale_factor(),
                saved,
            );
            return Ok(Some((rect, monitor)));
        }
    }
    Ok(None)
}

pub fn restore(window: &WebviewWindow) -> tauri::Result<()> {
    let normal = *window.state::<History>().normal.lock().unwrap();
    let saved = normal.or_else(|| {
        let dir = window.path().app_config_dir().ok()?;
        let bytes = fs::read(dir.join("window.json")).ok()?;
        serde_json::from_slice(&bytes).ok()
    });
    #[cfg(target_os = "macos")]
    if let Some((rect, monitor)) = menu_bar(window, saved)? {
        return rect.apply(window, &monitor);
    }
    if let Some(rect) = saved {
        if let Some(monitor) = window.monitor_from_point(rect.x.into(), rect.y.into())? {
            return rect.apply(window, &monitor);
        }
    }

    let p = window.cursor_position()?;
    if let Some(monitor) = window
        .monitor_from_point(p.x, p.y)?
        .or(window.primary_monitor()?)
    {
        let work = monitor.work_area();
        let scale = monitor.scale_factor();
        let width = saved.map_or(WIDTH, |s| s.width);
        let height = saved.map_or(HEIGHT, |s| s.height);
        let x = work.position.x
            + (work.size.width as f64 - (width + 12.) * scale)
                .round()
                .max(0.) as i32;
        let y = work.position.y
            + if cfg!(target_os = "macos") {
                (12. * scale).round() as i32
            } else {
                (work.size.height as f64 - (height + 12.) * scale)
                    .round()
                    .max(0.) as i32
            };
        Placement {
            x,
            y,
            width,
            height,
        }
        .apply(window, &monitor)?;
    }
    Ok(())
}

pub fn toggle_size(window: &WebviewWindow) -> tauri::Result<()> {
    if window.is_maximized()? {
        return window.unmaximize();
    }
    if let Some(monitor) = window.current_monitor()? {
        let rect = Placement::read(window)?;
        let next = rect.toggle(&mut window.state::<History>().compact.lock().unwrap());
        #[cfg(target_os = "macos")]
        if let Some((anchored, screen)) = menu_bar(window, Some(next))? {
            return anchored.apply(window, &screen);
        }
        next.apply(window, &monitor)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAVED: Placement = Placement {
        x: -1100,
        y: 145,
        width: 432.,
        height: 552.,
    };

    #[test]
    fn menu_bar_centers_on_the_icon_and_keeps_clear_of_the_dock_on_retina() {
        let work = tauri::PhysicalRect {
            position: PhysicalPosition::new(0, 60),
            size: PhysicalSize::new(2880, 1610),
        };
        let panel = Placement::under_icon(2000, 60, work, 2., None);
        assert_eq!((panel.x, panel.y), (1628, 76));
        assert_eq!((panel.width, panel.height), (WIDTH, HEIGHT));
        let wide = panel.toggle(&mut None);
        let panel = Placement::under_icon(2860, 60, work, 2., Some(wide));
        assert_eq!((panel.x, panel.y), (1184, 76));
        assert_eq!((panel.width, panel.height), (840., 789.));
    }

    #[test]
    fn menu_bar_keeps_custom_size_but_follows_the_icon_to_another_screen() {
        let work = tauri::PhysicalRect {
            position: PhysicalPosition::new(-1440, -180),
            size: PhysicalSize::new(1440, 900),
        };
        let panel = Placement::under_icon(-1410, -174, work, 1., Some(SAVED));
        assert_eq!((panel.x, panel.y), (-1432, -166));
        assert_eq!((panel.width, panel.height), (SAVED.width, SAVED.height));
    }

    #[test]
    fn restores_user_size_and_position_at_display_scale() {
        let saved = serde_json::to_vec(&SAVED).unwrap();
        let rect: Placement = serde_json::from_slice(&saved).unwrap();
        let (size, pos) = rect.fit(
            PhysicalPosition::new(-1440, 40),
            PhysicalSize::new(1440, 920),
            1.25,
        );
        assert_eq!(size, PhysicalSize::new(540, 690));
        assert_eq!(pos, PhysicalPosition::new(-1100, 145));
    }

    #[test]
    fn fits_a_smaller_work_area_without_losing_the_header() {
        let rect = Placement {
            x: 1380,
            y: -54,
            width: 840.,
            height: 860.,
        };
        let (size, pos) = rect.fit(
            PhysicalPosition::new(0, 30),
            PhysicalSize::new(1280, 720),
            1.,
        );
        assert_eq!(size, PhysicalSize::new(840, 720));
        assert_eq!(pos, PhysicalPosition::new(440, 30));
    }

    #[test]
    fn follows_manual_width_and_returns_to_custom_compact_bounds() {
        let mut compact = None;
        let wide = SAVED.toggle(&mut compact);
        assert!(wide.width >= WIDE_AT);
        assert_eq!(wide.toggle(&mut compact), SAVED);
        let manual = Placement {
            width: WIDE_AT,
            ..SAVED
        };
        assert_eq!(manual.toggle(&mut compact).width, WIDTH);
        assert!(
            Placement {
                width: WIDE_AT - 1.,
                ..SAVED
            }
            .toggle(&mut compact)
            .width
                >= WIDE_AT
        );
    }
}
