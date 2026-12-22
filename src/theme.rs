//! Themes: built-in TOML files plus user files in `~/.config/termnl/themes/`.

use std::collections::BTreeMap;
use std::path::Path;

use crate::frame::Color;

pub const BUILTIN: &[(&str, &str)] = &[
    ("catppuccin", include_str!("../themes/catppuccin.toml")),
    ("gruvbox", include_str!("../themes/gruvbox.toml")),
    ("nord", include_str!("../themes/nord.toml")),
    ("tokyonight", include_str!("../themes/tokyonight.toml")),
    ("mono", include_str!("../themes/mono.toml")),
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Theme {
    pub active_border: Color,
    pub inactive_border: Color,
    pub title_active: Color,
    pub title_inactive: Color,
    pub bar_bg: Color,
    pub bar_fg: Color,
    pub workspace_active_bg: Color,
    pub workspace_active_fg: Color,
    pub workspace_occupied_fg: Color,
    pub workspace_empty_fg: Color,
    pub accent: Color,
    pub palette_bg: Color,
    pub palette_fg: Color,
    pub palette_match: Color,
    pub palette_selected_bg: Color,
    pub selection_bg: Color,
    pub mode_bg: Color,
    pub mode_fg: Color,
}

impl Default for Theme {
    fn default() -> Theme {
        let mut t = Theme::blank();
        // The first built-in is always valid (checked by a test).
        let _ = t.apply_toml(BUILTIN[0].1);
        t
    }
}

impl Theme {
    fn blank() -> Theme {
        let d = Color::Default;
        Theme {
            active_border: d,
            inactive_border: d,
            title_active: d,
            title_inactive: d,
            bar_bg: d,
            bar_fg: d,
            workspace_active_bg: d,
            workspace_active_fg: d,
            workspace_occupied_fg: d,
            workspace_empty_fg: d,
            accent: d,
            palette_bg: d,
            palette_fg: d,
            palette_match: d,
            palette_selected_bg: d,
            selection_bg: d,
            mode_bg: d,
            mode_fg: d,
        }
    }

    pub const KEYS: &[&str] = &[
        "active_border", "inactive_border", "title_active", "title_inactive", "bar_bg", "bar_fg",
        "workspace_active_bg", "workspace_active_fg", "workspace_occupied_fg", "workspace_empty_fg",
        "accent", "palette_bg", "palette_fg", "palette_match", "palette_selected_bg", "selection_bg",
        "mode_bg", "mode_fg",
    ];

    fn slot(&mut self, key: &str) -> Option<&mut Color> {
        Some(match key {
            "active_border" => &mut self.active_border,
            "inactive_border" => &mut self.inactive_border,
            "title_active" => &mut self.title_active,
            "title_inactive" => &mut self.title_inactive,
            "bar_bg" => &mut self.bar_bg,
            "bar_fg" => &mut self.bar_fg,
            "workspace_active_bg" => &mut self.workspace_active_bg,
            "workspace_active_fg" => &mut self.workspace_active_fg,
            "workspace_occupied_fg" => &mut self.workspace_occupied_fg,
            "workspace_empty_fg" => &mut self.workspace_empty_fg,
            "accent" => &mut self.accent,
            "palette_bg" => &mut self.palette_bg,
            "palette_fg" => &mut self.palette_fg,
            "palette_match" => &mut self.palette_match,
            "palette_selected_bg" => &mut self.palette_selected_bg,
            "selection_bg" => &mut self.selection_bg,
            "mode_bg" => &mut self.mode_bg,
            "mode_fg" => &mut self.mode_fg,
            _ => return None,
        })
    }

    /// Set one color. Errors name the key and value.
    pub fn set(&mut self, key: &str, value: &str) -> Result<(), String> {
        let color = Color::parse(value).ok_or_else(|| format!("`{value}` is not a color for `{key}` (use \"#rrggbb\", 0-255 or a name)"))?;
        let slot = self.slot(key).ok_or_else(|| format!("unknown color `{key}`; known: {}", Theme::KEYS.join(", ")))?;
        *slot = color;
        Ok(())
    }

    /// Apply `key = "color"` pairs from a theme file.
    pub fn apply_toml(&mut self, src: &str) -> Result<(), String> {
        let table: toml::Table = src.parse().map_err(|e: toml::de::Error| e.message().to_string())?;
        for (k, v) in table {
            if k == "name" {
                continue;
            }
            let s = v.as_str().ok_or_else(|| format!("`{k}` must be a string like \"#89b4fa\""))?;
            self.set(&k, s)?;
        }
        Ok(())
    }

    pub fn apply_overrides(&mut self, colors: &BTreeMap<String, String>) -> Result<(), String> {
        for (k, v) in colors {
            self.set(k, v)?;
        }
        Ok(())
    }

    /// Load a theme by name: user file first, then built-in.
    pub fn load(name: &str, themes_dir: &Path) -> Result<Theme, String> {
        let mut t = Theme::default();
        let user = themes_dir.join(format!("{name}.toml"));
        if let Ok(src) = std::fs::read_to_string(&user) {
            t.apply_toml(&src).map_err(|e| format!("{}: {e}", user.display()))?;
            return Ok(t);
        }
        match BUILTIN.iter().find(|(n, _)| *n == name) {
            Some((_, src)) => {
                t.apply_toml(src)?;
                Ok(t)
            }
            None => Err(format!(
                "unknown theme `{name}`; built-in themes: {}, or add {}",
                BUILTIN.iter().map(|(n, _)| *n).collect::<Vec<_>>().join(", "),
                user.display()
            )),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtins_are_complete_and_valid() {
        for (name, src) in BUILTIN {
            let table: toml::Table = src.parse().unwrap();
            for key in Theme::KEYS {
                assert!(table.contains_key(*key), "{name} is missing {key}");
            }
            let mut t = Theme::blank();
            t.apply_toml(src).unwrap_or_else(|e| panic!("{name}: {e}"));
        }
    }

    #[test]
    fn overrides_and_errors() {
        let mut t = Theme::default();
        t.set("accent", "#010203").unwrap();
        assert_eq!(t.accent, Color::Rgb(1, 2, 3));
        assert!(t.set("accent", "blurple").unwrap_err().contains("not a color"));
        assert!(t.set("nope", "#fff").unwrap_err().contains("unknown color"));
        let dir = std::env::temp_dir().join("termnl-no-such-themes");
        assert!(Theme::load("nope", &dir).unwrap_err().contains("built-in themes"));
        assert!(Theme::load("nord", &dir).is_ok());
    }
}
