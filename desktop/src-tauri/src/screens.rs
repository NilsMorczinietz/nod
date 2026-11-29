//! The screens the island can appear on, and which of them the user picked.
use serde::Serialize;
use tauri::{AppHandle, Monitor};

use crate::store::{Prefs, ScreenChoice};

/// A connected screen as the settings list shows it.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Screen {
    /// Windows device name ("\\.\DISPLAY2"); what the preference stores.
    pub id: String,
    /// The monitor's own name ("DELL U2720Q"), or "Built-in display".
    pub name: String,
    pub primary: bool,
    /// Resolution in physical pixels.
    pub width: u32,
    pub height: u32,
}

/// Connected monitors, the primary one first, then left to right.
pub fn monitors(app: &AppHandle) -> Vec<Monitor> {
    let primary = app.primary_monitor().ok().flatten();
    let primary_id = primary.as_ref().and_then(|m| m.name().cloned());
    let mut monitors = app.available_monitors().unwrap_or_default();
    if monitors.is_empty() {
        monitors.extend(primary);
    }
    monitors.sort_by_key(|m| {
        let is_primary = m.name().is_some() && m.name() == primary_id.as_ref();
        (!is_primary, m.position().x, m.position().y)
    });
    monitors
}

/// Lists the connected screens with readable names.
pub fn list(app: &AppHandle) -> Vec<Screen> {
    let names = platform::friendly_names();
    monitors(app)
        .into_iter()
        .enumerate()
        .map(|(index, monitor)| {
            let id = monitor.name().cloned().unwrap_or_default();
            let name = names
                .iter()
                .find(|(device, _)| *device == id)
                .map(|(_, name)| name.clone())
                .unwrap_or_else(|| format!("Screen {}", index + 1));
            Screen {
                name,
                primary: index == 0,
                width: monitor.size().width,
                height: monitor.size().height,
                id,
            }
        })
        .collect()
}

/// The monitors the island should appear on, the primary one first. Falls back
/// to the primary screen when none of the chosen screens is connected.
pub fn targets(app: &AppHandle, prefs: &Prefs) -> Vec<Monitor> {
    let mut monitors = monitors(app);
    match prefs.screens {
        ScreenChoice::All => monitors,
        ScreenChoice::Main => {
            monitors.truncate(1);
            monitors
        }
        ScreenChoice::Selected => {
            let chosen: Vec<Monitor> = monitors
                .iter()
                .filter(|m| {
                    m.name()
                        .is_some_and(|id| prefs.selected_screens.contains(id))
                })
                .cloned()
                .collect();
            if chosen.is_empty() {
                monitors.truncate(1);
                monitors
            } else {
                chosen
            }
        }
    }
}

#[cfg(windows)]
mod platform {
    use windows::Win32::Devices::Display::{
        DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME, DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME,
        DISPLAYCONFIG_MODE_INFO, DISPLAYCONFIG_OUTPUT_TECHNOLOGY_DISPLAYPORT_EMBEDDED,
        DISPLAYCONFIG_OUTPUT_TECHNOLOGY_INTERNAL, DISPLAYCONFIG_OUTPUT_TECHNOLOGY_UDI_EMBEDDED,
        DISPLAYCONFIG_PATH_INFO, DISPLAYCONFIG_SOURCE_DEVICE_NAME,
        DISPLAYCONFIG_TARGET_DEVICE_NAME, DisplayConfigGetDeviceInfo, GetDisplayConfigBufferSizes,
        QDC_ONLY_ACTIVE_PATHS, QueryDisplayConfig,
    };
    use windows::Win32::Foundation::ERROR_SUCCESS;

    fn text(buffer: &[u16]) -> String {
        let end = buffer.iter().position(|&c| c == 0).unwrap_or(buffer.len());
        String::from_utf16_lossy(&buffer[..end]).trim().to_owned()
    }

    /// (GDI device name, monitor name) for every active display path.
    pub fn friendly_names() -> Vec<(String, String)> {
        let mut path_count = 0u32;
        let mut mode_count = 0u32;
        // SAFETY: the out pointers are valid u32s; the arrays are sized from
        // GetDisplayConfigBufferSizes and the counts are updated to what was written.
        unsafe {
            if GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut path_count, &mut mode_count)
                != ERROR_SUCCESS
            {
                return Vec::new();
            }
            let mut paths = vec![DISPLAYCONFIG_PATH_INFO::default(); path_count as usize];
            let mut modes = vec![DISPLAYCONFIG_MODE_INFO::default(); mode_count as usize];
            if QueryDisplayConfig(
                QDC_ONLY_ACTIVE_PATHS,
                &mut path_count,
                paths.as_mut_ptr(),
                &mut mode_count,
                modes.as_mut_ptr(),
                None,
            ) != ERROR_SUCCESS
            {
                return Vec::new();
            }
            paths.truncate(path_count as usize);
            paths
                .iter()
                .filter_map(|path| {
                    let mut source = DISPLAYCONFIG_SOURCE_DEVICE_NAME::default();
                    source.header.r#type = DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME;
                    source.header.size = size_of::<DISPLAYCONFIG_SOURCE_DEVICE_NAME>() as u32;
                    source.header.adapterId = path.sourceInfo.adapterId;
                    source.header.id = path.sourceInfo.id;
                    if DisplayConfigGetDeviceInfo(&mut source.header) != 0 {
                        return None;
                    }
                    let mut target = DISPLAYCONFIG_TARGET_DEVICE_NAME::default();
                    target.header.r#type = DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME;
                    target.header.size = size_of::<DISPLAYCONFIG_TARGET_DEVICE_NAME>() as u32;
                    target.header.adapterId = path.targetInfo.adapterId;
                    target.header.id = path.targetInfo.id;
                    if DisplayConfigGetDeviceInfo(&mut target.header) != 0 {
                        return None;
                    }
                    let internal = [
                        DISPLAYCONFIG_OUTPUT_TECHNOLOGY_INTERNAL,
                        DISPLAYCONFIG_OUTPUT_TECHNOLOGY_DISPLAYPORT_EMBEDDED,
                        DISPLAYCONFIG_OUTPUT_TECHNOLOGY_UDI_EMBEDDED,
                    ]
                    .contains(&target.outputTechnology);
                    let name = match text(&target.monitorFriendlyDeviceName) {
                        _ if internal => "Built-in display".to_owned(),
                        name if name.is_empty() => return None,
                        name => name,
                    };
                    Some((text(&source.viewGdiDeviceName), name))
                })
                .collect()
        }
    }
}

#[cfg(not(windows))]
mod platform {
    pub fn friendly_names() -> Vec<(String, String)> {
        Vec::new()
    }
}
