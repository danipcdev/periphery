use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use gpui::{Hsla, Rgba};
use notify::{Event, RecommendedWatcher, RecursiveMode, Watcher};
use serde::Deserialize;
use tracing::{debug, warn};

/// Semantic color tokens derived from Omarchy's active `colors.toml` (or dark fallback).
#[derive(Debug, Clone, PartialEq)]
pub struct ThemePalette {
    pub bg: Hsla,
    pub surface: Hsla,
    pub surface_hover: Hsla,
    pub border: Hsla,
    pub text: Hsla,
    pub text_muted: Hsla,
    pub accent: Hsla,
    pub accent_fg: Hsla,
    pub battery_high: Hsla,
    pub battery_mid: Hsla,
    pub battery_low: Hsla,
    pub is_light: bool,
    pub source_name: String,
}

impl ThemePalette {
    pub fn fallback_dark() -> Self {
        Self::from_raw_colors(&OmarchyColorsToml::default(), "Fallback Dark")
    }

    pub fn battery_color(&self, percentage: Option<u8>) -> Hsla {
        match percentage {
            Some(p) if p >= 50 => self.battery_high,
            Some(p) if p >= 20 => self.battery_mid,
            Some(_) => self.battery_low,
            None => self.text_muted,
        }
    }

    fn from_raw_colors(raw: &OmarchyColorsToml, source_name: &str) -> Self {
        let bg_rgb = raw
            .background
            .as_deref()
            .and_then(parse_hex_rgb)
            .unwrap_or((0x1a, 0x1b, 0x26));
        let fg_rgb = raw
            .bright_foreground
            .as_deref()
            .or(raw.foreground.as_deref())
            .and_then(parse_hex_rgb)
            .unwrap_or((0xc0, 0xca, 0xf5));
        let accent_rgb = raw
            .accent
            .as_deref()
            .or(raw.blue.as_deref())
            .or(raw.color4.as_deref())
            .and_then(parse_hex_rgb)
            .unwrap_or((0x7a, 0xa2, 0xf7));
        let red_rgb = raw
            .red
            .as_deref()
            .or(raw.color1.as_deref())
            .and_then(parse_hex_rgb)
            .unwrap_or((0xf7, 0x76, 0x8e));
        let green_rgb = raw
            .green
            .as_deref()
            .or(raw.color2.as_deref())
            .and_then(parse_hex_rgb)
            .unwrap_or((0x9e, 0xce, 0x6a));
        let yellow_rgb = raw
            .yellow
            .as_deref()
            .or(raw.color3.as_deref())
            .and_then(parse_hex_rgb)
            .unwrap_or((0xe0, 0xaf, 0x68));
        let muted_rgb = raw
            .dark_foreground
            .as_deref()
            .or(raw.muted.as_deref())
            .or(raw.color8.as_deref())
            .and_then(parse_hex_rgb)
            .unwrap_or_else(|| blend_rgb(bg_rgb, fg_rgb, 0.55));

        let is_light = match raw.mode.as_deref() {
            Some("light") => true,
            Some("dark") => false,
            _ => relative_luminance(bg_rgb) > 0.5,
        };

        let surface_rgb = raw
            .lighter_background
            .as_deref()
            .and_then(parse_hex_rgb)
            .filter(|&c| c != bg_rgb)
            .unwrap_or_else(|| {
                if is_light {
                    blend_rgb(bg_rgb, (0x00, 0x00, 0x00), 0.04)
                } else {
                    blend_rgb(bg_rgb, fg_rgb, 0.06)
                }
            });

        let surface_hover_rgb = raw
            .selection
            .as_deref()
            .and_then(parse_hex_rgb)
            .filter(|&c| c != surface_rgb)
            .unwrap_or_else(|| {
                if is_light {
                    blend_rgb(bg_rgb, (0x00, 0x00, 0x00), 0.08)
                } else {
                    blend_rgb(bg_rgb, fg_rgb, 0.11)
                }
            });

        let border_rgb = raw
            .muted
            .as_deref()
            .and_then(parse_hex_rgb)
            .map(|m| blend_rgb(bg_rgb, m, 0.55))
            .unwrap_or_else(|| blend_rgb(bg_rgb, fg_rgb, if is_light { 0.14 } else { 0.13 }));

        // Ensure muted text stays readable even when a theme's muted color is very close to bg.
        let text_muted_rgb = if contrast_ratio(bg_rgb, muted_rgb) < 3.0 {
            blend_rgb(bg_rgb, fg_rgb, 0.62)
        } else {
            muted_rgb
        };

        let accent_fg_rgb = if relative_luminance(accent_rgb) > 0.42 {
            (0x11, 0x13, 0x1a)
        } else {
            (0xf8, 0xf8, 0xf2)
        };

        Self {
            bg: rgb_to_hsla(bg_rgb),
            surface: rgb_to_hsla(surface_rgb),
            surface_hover: rgb_to_hsla(surface_hover_rgb),
            border: rgb_to_hsla(border_rgb),
            text: rgb_to_hsla(fg_rgb),
            text_muted: rgb_to_hsla(text_muted_rgb),
            accent: rgb_to_hsla(accent_rgb),
            accent_fg: rgb_to_hsla(accent_fg_rgb),
            battery_high: rgb_to_hsla(green_rgb),
            battery_mid: rgb_to_hsla(yellow_rgb),
            battery_low: rgb_to_hsla(red_rgb),
            is_light,
            source_name: source_name.to_string(),
        }
    }
}

#[derive(Debug, Default, Deserialize)]
struct OmarchyColorsToml {
    mode: Option<String>,
    accent: Option<String>,
    selection: Option<String>,
    muted: Option<String>,
    background: Option<String>,
    lighter_background: Option<String>,
    foreground: Option<String>,
    bright_foreground: Option<String>,
    dark_foreground: Option<String>,
    red: Option<String>,
    yellow: Option<String>,
    green: Option<String>,
    blue: Option<String>,
    color1: Option<String>,
    color2: Option<String>,
    color3: Option<String>,
    color4: Option<String>,
    color8: Option<String>,
}

/// Candidate Omarchy `current/` directories (modern XDG state first, legacy XDG config fallback).
fn omarchy_current_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Ok(state) = env::var("XDG_STATE_HOME")
        && !state.is_empty()
    {
        dirs.push(PathBuf::from(state).join("omarchy/current"));
    } else if let Ok(home) = env::var("HOME") {
        dirs.push(PathBuf::from(&home).join(".local/state/omarchy/current"));
    }

    if let Ok(config) = env::var("XDG_CONFIG_HOME")
        && !config.is_empty()
    {
        dirs.push(PathBuf::from(config).join("omarchy/current"));
    } else if let Ok(home) = env::var("HOME") {
        dirs.push(PathBuf::from(home).join(".config/omarchy/current"));
    }

    dirs
}

/// Resolve the active Omarchy `current/` directory containing `theme/colors.toml`.
pub fn omarchy_current_dir() -> Option<PathBuf> {
    let dirs = omarchy_current_dirs();
    dirs.iter()
        .find(|dir| dir.join("theme/colors.toml").exists())
        .cloned()
        .or_else(|| dirs.into_iter().find(|dir| dir.exists()))
}

/// Resolve the active Omarchy `colors.toml` path.
pub fn omarchy_colors_path() -> Option<PathBuf> {
    omarchy_current_dir().map(|dir| dir.join("theme/colors.toml"))
}

/// Load the currently active Omarchy theme palette, falling back to a dark theme if absent.
pub fn load_omarchy_theme() -> ThemePalette {
    let Some(current_dir) = omarchy_current_dir() else {
        return ThemePalette::fallback_dark();
    };
    load_omarchy_theme_from_current_dir(&current_dir)
}

pub fn load_omarchy_theme_from_current_dir(current_dir: &Path) -> ThemePalette {
    let colors_path = current_dir.join("theme/colors.toml");
    let theme_name = fs::read_to_string(current_dir.join("theme.name"))
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "Omarchy".to_string());

    load_omarchy_theme_from_path_with_name(&colors_path, &theme_name)
}

pub fn load_omarchy_theme_from_path(path: &Path) -> ThemePalette {
    load_omarchy_theme_from_path_with_name(path, "Omarchy")
}

fn load_omarchy_theme_from_path_with_name(path: &Path, source_name: &str) -> ThemePalette {
    let Ok(contents) = fs::read_to_string(path) else {
        debug!(
            "Omarchy theme not found at {}, using fallback",
            path.display()
        );
        return ThemePalette::fallback_dark();
    };
    parse_omarchy_toml_named(&contents, source_name).unwrap_or_else(|| {
        warn!("Failed to parse Omarchy colors.toml at {}", path.display());
        ThemePalette::fallback_dark()
    })
}

pub fn parse_omarchy_toml(contents: &str) -> Option<ThemePalette> {
    parse_omarchy_toml_named(contents, "Omarchy")
}

pub fn parse_omarchy_toml_named(contents: &str, source_name: &str) -> Option<ThemePalette> {
    let parsed: OmarchyColorsToml = toml::from_str(contents).ok()?;
    Some(ThemePalette::from_raw_colors(&parsed, source_name))
}

/// Watch Omarchy's active theme directory (`~/.local/state/omarchy/current` or legacy
/// `~/.config/omarchy/current`) for theme switches (`theme.generation`, `theme.name`, symlink
/// swaps, and `colors.toml` updates) and push updated palettes over the returned channel.
pub fn spawn_theme_watcher() -> async_channel::Receiver<ThemePalette> {
    let (tx, rx) = async_channel::unbounded();

    let Some(current_dir) = omarchy_current_dir() else {
        return rx;
    };
    if !current_dir.exists() {
        return rx;
    }

    std::thread::Builder::new()
        .name("periphery-theme-watcher".to_string())
        .spawn(move || {
            let (notify_tx, notify_rx) = std::sync::mpsc::channel::<notify::Result<Event>>();
            let Ok(mut watcher): notify::Result<RecommendedWatcher> =
                notify::recommended_watcher(move |res| {
                    let _ = notify_tx.send(res);
                })
            else {
                return;
            };

            // Watch `current/` non-recursively to catch atomic symlink/generation swaps, plus
            // `current/theme/` for direct `colors.toml` edits.
            if let Err(err) = watcher.watch(&current_dir, RecursiveMode::NonRecursive) {
                warn!("Could not watch Omarchy theme directory: {err}");
                return;
            }
            let theme_dir = current_dir.join("theme");
            if theme_dir.exists() {
                let _ = watcher.watch(&theme_dir, RecursiveMode::NonRecursive);
            }

            let mut last_palette = load_omarchy_theme_from_current_dir(&current_dir);
            while notify_rx.recv().is_ok() {
                // Debounce rapid file/symlink swaps when Omarchy switches themes.
                std::thread::sleep(Duration::from_millis(150));
                while notify_rx.try_recv().is_ok() {}

                // Re-register watch on `current/theme` in case Omarchy swapped the directory/symlink.
                let theme_dir = current_dir.join("theme");
                if theme_dir.exists() {
                    let _ = watcher.watch(&theme_dir, RecursiveMode::NonRecursive);
                }

                let updated = load_omarchy_theme_from_current_dir(&current_dir);
                if updated != last_palette {
                    last_palette = updated.clone();
                    if tx.send_blocking(updated).is_err() {
                        break;
                    }
                }
            }
        })
        .ok();

    rx
}

fn parse_hex_rgb(raw: &str) -> Option<(u8, u8, u8)> {
    let hex = raw.trim().strip_prefix('#').unwrap_or(raw.trim());
    if hex.len() != 6 {
        return None;
    }
    let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
    let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
    let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
    Some((r, g, b))
}

fn rgb_to_hsla((r, g, b): (u8, u8, u8)) -> Hsla {
    Rgba {
        r: f32::from(r) / 255.0,
        g: f32::from(g) / 255.0,
        b: f32::from(b) / 255.0,
        a: 1.0,
    }
    .into()
}

fn blend_rgb(a: (u8, u8, u8), b: (u8, u8, u8), weight_b: f32) -> (u8, u8, u8) {
    let w = weight_b.clamp(0.0, 1.0);
    let mix = |ca: u8, cb: u8| -> u8 {
        ((f32::from(ca) * (1.0 - w)) + (f32::from(cb) * w))
            .round()
            .clamp(0.0, 255.0) as u8
    };
    (mix(a.0, b.0), mix(a.1, b.1), mix(a.2, b.2))
}

fn relative_luminance((r, g, b): (u8, u8, u8)) -> f32 {
    let to_linear = |c: u8| -> f32 {
        let s = f32::from(c) / 255.0;
        if s <= 0.03928 {
            s / 12.92
        } else {
            ((s + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * to_linear(r) + 0.7152 * to_linear(g) + 0.0722 * to_linear(b)
}

fn contrast_ratio(a: (u8, u8, u8), b: (u8, u8, u8)) -> f32 {
    let la = relative_luminance(a);
    let lb = relative_luminance(b);
    let (hi, lo) = if la > lb { (la, lb) } else { (lb, la) };
    (hi + 0.05) / (lo + 0.05)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_modern_omarchy_state_colors_toml() {
        let toml = r##"
mode = "dark"
accent = "#7aa2f7"
selection = "#292e42"
muted = "#414868"
background = "#1a1b26"
lighter_background = "#24283b"
foreground = "#a9b1d6"
dark_foreground = "#565f89"
bright_foreground = "#c0caf5"
red = "#f7768e"
yellow = "#e0af68"
green = "#9ece6a"
"##;
        let palette = parse_omarchy_toml_named(toml, "tokyo-night").expect("valid modern toml");
        assert!(!palette.is_light);
        assert_eq!(palette.source_name, "tokyo-night");
        assert_eq!(palette.surface, rgb_to_hsla((0x24, 0x28, 0x3b)));
        assert_eq!(palette.surface_hover, rgb_to_hsla((0x29, 0x2e, 0x42)));
        assert_eq!(palette.battery_color(Some(85)), palette.battery_high);
        assert_eq!(palette.battery_color(Some(35)), palette.battery_mid);
        assert_eq!(palette.battery_color(Some(12)), palette.battery_low);
    }

    #[test]
    fn detects_light_theme_automatically_from_background_luminance() {
        let toml = r##"
accent = "#1e66f5"
background = "#eff1f5"
foreground = "#4c4f69"
color1 = "#d20f39"
color2 = "#40a02b"
color3 = "#df8e1d"
"##;
        let palette = parse_omarchy_toml(toml).expect("valid light toml");
        assert!(palette.is_light);
    }

    #[test]
    fn missing_file_returns_fallback_dark_palette() {
        let palette = load_omarchy_theme_from_path(Path::new("/nonexistent/colors.toml"));
        assert!(!palette.is_light);
        assert_eq!(palette.source_name, "Fallback Dark");
    }
}
