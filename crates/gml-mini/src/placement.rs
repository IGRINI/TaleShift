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
        let (size, pos) = self.fit(work.position, work.size, monitor.scale_factor());
        window.set_position(pos)?;
        window.set_size(size)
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

pub fn restore(window: &WebviewWindow) -> tauri::Result<()> {
    let saved = window
        .path()
        .app_config_dir()
        .ok()
        .and_then(|dir| fs::read(dir.join("window.json")).ok())
        .and_then(|bytes| serde_json::from_slice::<Placement>(&bytes).ok());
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
