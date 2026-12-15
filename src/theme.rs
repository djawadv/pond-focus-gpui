//! Reads the live Pond theme selection and palettes, read-only.
//!
//! `~/.config/pond-interface/theme.json` names a theme (`wisteria` by
//! default). The palette is resolved from the QML files in
//! `/usr/share/pond-interface/shell/themes`, following the
//! `Unthemed -> Daylight -> <Theme>` inheritance chain. Missing or broken
//! files fall back to the baked Wisteria palette, exactly like the Qt app's
//! `ThemeMirror`.
//!
//! The parser understands only the constructs those palette files use:
//! `"#RRGGBB"` strings, named colours, `Qt.alpha`, `Qt.rgba`, `Qt.tint`,
//! numeric arithmetic, property references, `Gradient` blocks and `null`.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

const KNOWN_THEMES: [&str; 5] = ["unthemed", "daylight", "hazel", "wisteria", "north"];

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Color {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

impl Color {
    pub const fn new(r: f32, g: f32, b: f32, a: f32) -> Self {
        Color { r, g, b, a }
    }

    pub const fn hex(value: u32, alpha: f32) -> Self {
        let [_, r, g, b] = value.to_be_bytes();
        Color {
            r: r as f32 / 255.0,
            g: g as f32 / 255.0,
            b: b as f32 / 255.0,
            a: alpha,
        }
    }

    pub fn with_alpha(self, alpha: f32) -> Self {
        Color { a: alpha, ..self }
    }

    pub fn rgb(self) -> (u8, u8, u8) {
        (
            (self.r.clamp(0.0, 1.0) * 255.0).round() as u8,
            (self.g.clamp(0.0, 1.0) * 255.0).round() as u8,
            (self.b.clamp(0.0, 1.0) * 255.0).round() as u8,
        )
    }
}

/// The semantic tokens Pond Focus uses. Everything else in the palette files
/// is ignored.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Palette {
    pub text: Color,
    pub panel_surface: Color,
    pub panel_border: Color,
    pub panel_gradient_top: Color,
    pub drawer_row_hover: Color,
    pub today_fill: Color,
    pub control_fill: Color,
    pub outline: Color,
}

impl Palette {
    /// Baked copy of the Qt app's `ThemeMirror` fallback.
    pub const fn wisteria() -> Self {
        Palette {
            text: Color::new(1.0, 1.0, 1.0, 1.0),
            panel_surface: Color::new(32.0 / 255.0, 32.0 / 255.0, 32.0 / 255.0, 0.8),
            panel_border: Color::new(69.0 / 255.0, 58.0 / 255.0, 85.0 / 255.0, 1.0),
            panel_gradient_top: Color::new(27.0 / 255.0, 27.0 / 255.0, 51.0 / 255.0, 0.9),
            drawer_row_hover: Color::new(240.0 / 255.0, 215.0 / 255.0, 1.0, 0.1),
            today_fill: Color::hex(0xD1C9FF, 1.0),
            control_fill: Color::new(1.0, 1.0, 1.0, 0.05),
            outline: Color::new(1.0, 1.0, 1.0, 0.10),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
struct FileStamp {
    path: PathBuf,
    stamp: Option<(SystemTime, u64)>,
}

/// Watches the theme selection and resolved palette files. Poll it from the
/// app ticker; a change returns `true` so the view can repaint.
pub struct ThemeWatcher {
    pub theme_name: String,
    pub palette: Palette,
    config_path: PathBuf,
    themes_dir: PathBuf,
    signature: Vec<FileStamp>,
}

impl ThemeWatcher {
    pub fn load() -> Self {
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."));
        let config_path = home.join(".config/pond-interface/theme.json");
        let themes_dir = PathBuf::from("/usr/share/pond-interface/shell/themes");
        let theme_name = read_theme_name(&config_path).unwrap_or_else(|| "wisteria".to_string());
        let palette = palette_for(&theme_name, &themes_dir).unwrap_or_else(|_| Palette::wisteria());
        let mut watcher = ThemeWatcher {
            theme_name,
            palette,
            config_path,
            themes_dir,
            signature: Vec::new(),
        };
        watcher.signature = watcher.stamps();
        watcher
    }

    /// Returns `true` when the selection or any palette file changed.
    pub fn refresh(&mut self) -> bool {
        let mut changed = false;
        match read_theme_name(&self.config_path) {
            Some(name) if name != self.theme_name => {
                self.theme_name = name;
                changed = true;
            }
            _ => {}
        }

        let stamps = self.stamps();
        if stamps != self.signature {
            self.signature = stamps;
            changed = true;
        }

        if changed {
            self.palette = palette_for(&self.theme_name, &self.themes_dir)
                .unwrap_or_else(|_| Palette::wisteria());
        }
        changed
    }

    fn stamps(&self) -> Vec<FileStamp> {
        self.chain_paths()
            .into_iter()
            .map(|path| {
                let stamp = fs::metadata(&path)
                    .ok()
                    .and_then(|meta| meta.modified().ok().map(|time| (time, meta.len())));
                FileStamp { path, stamp }
            })
            .collect()
    }

    fn chain_paths(&self) -> Vec<PathBuf> {
        chain_names(&self.theme_name)
            .into_iter()
            .map(|name| self.themes_dir.join(format!("{}.qml", title_case(name))))
            .collect()
    }
}

fn chain_names(theme: &str) -> Vec<&'static str> {
    match theme {
        "unthemed" => vec!["unthemed"],
        "daylight" => vec!["unthemed", "daylight"],
        "hazel" => vec!["unthemed", "daylight", "hazel"],
        "north" => vec!["unthemed", "daylight", "north"],
        _ => vec!["unthemed", "daylight", "wisteria"],
    }
}

fn title_case(name: &str) -> String {
    let mut chars = name.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
        None => String::new(),
    }
}

fn read_theme_name(path: &Path) -> Option<String> {
    let bytes = fs::read(path).ok()?;
    let value: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
    let name = value.get("theme")?.as_str()?.to_ascii_lowercase();
    KNOWN_THEMES.contains(&name.as_str()).then_some(name)
}

fn palette_for(theme: &str, themes_dir: &Path) -> Result<Palette, String> {
    let names = chain_names(theme);
    let mut sources = Vec::new();
    for name in &names {
        let path = themes_dir.join(format!("{}.qml", title_case(name)));
        let source = fs::read_to_string(&path)
            .map_err(|error| format!("reading {}: {error}", path.display()))?;
        sources.push(source);
    }
    palette_from_sources(&sources)
}

fn palette_from_sources(sources: &[String]) -> Result<Palette, String> {
    let mut env: HashMap<String, Value> = HashMap::new();
    for source in sources {
        apply_source(source, &mut env)?;
    }
    Palette::from_env(&env)
}

impl Palette {
    fn from_env(env: &HashMap<String, Value>) -> Result<Palette, String> {
        let color = |name: &str| -> Result<Color, String> {
            match env.get(name) {
                Some(Value::Color(color)) => Ok(*color),
                _ => Err(format!("missing colour {name}")),
            }
        };
        let panel_surface = color("panelSurface")?;
        let panel_gradient_top = match env.get("panelGradient") {
            Some(Value::Gradient(stops)) => stops
                .first()
                .map(|(_, color)| *color)
                .unwrap_or(panel_surface),
            _ => panel_surface,
        };
        Ok(Palette {
            text: color("text")?,
            panel_surface,
            panel_border: color("panelBorder")?,
            panel_gradient_top,
            drawer_row_hover: color("drawerRowHover")?,
            today_fill: color("todayFill")?,
            control_fill: color("controlFill")?,
            outline: color("outline")?,
        })
    }
}

#[derive(Clone, Debug)]
#[allow(dead_code)]
enum Value {
    Color(Color),
    Number(f32),
    Bool(bool),
    Gradient(Vec<(f32, Color)>),
    Null,
}

fn apply_source(source: &str, env: &mut HashMap<String, Value>) -> Result<(), String> {
    let mut lines = source.lines().peekable();
    while let Some(line) = lines.next() {
        let trimmed = line.trim();
        // Palette files use both `property color x: ...` (Unthemed) and bare
        // `x: ...` overrides (daylight and named themes).
        let rest = trimmed.strip_prefix("property ").unwrap_or(trimmed);
        if rest.starts_with("import") || rest.starts_with("GradientStop") {
            continue;
        }
        let Some((signature, value)) = rest.split_once(':') else {
            continue;
        };
        let mut words = signature.split_whitespace();
        let first = words.next().unwrap_or("");
        let name = words.next().unwrap_or(first);
        if name.is_empty() || !name.chars().next().is_some_and(|ch| ch.is_alphabetic()) {
            continue;
        }

        let mut expression = value.trim().to_string();
        if let Some(comment) = expression.find("//") {
            expression.truncate(comment);
            expression = expression.trim_end().to_string();
        }

        if expression.starts_with("Gradient") {
            let mut depth = brace_delta(&expression);
            while depth > 0 {
                let Some(next) = lines.next() else { break };
                expression.push('\n');
                expression.push_str(next);
                depth += brace_delta(next);
            }
        }

        if let Ok(value) = eval(&expression, env) {
            env.insert(name.to_string(), value);
        }
    }
    Ok(())
}

fn brace_delta(text: &str) -> i32 {
    text.chars().fold(0, |depth, ch| match ch {
        '{' => depth + 1,
        '}' => depth - 1,
        _ => depth,
    })
}

fn eval(expression: &str, env: &HashMap<String, Value>) -> Result<Value, String> {
    let expression = expression.trim().trim_end_matches(';').trim();
    if expression.is_empty() {
        return Err("empty expression".into());
    }

    if let Some(inner) = call_arguments(expression, "Qt.alpha") {
        let args = split_arguments(inner);
        if args.len() != 2 {
            return Err("Qt.alpha expects 2 arguments".into());
        }
        let color = eval_color(args[0], env)?;
        let alpha = eval_number(args[1], env)?;
        return Ok(Value::Color(color.with_alpha(alpha.clamp(0.0, 1.0))));
    }

    if let Some(inner) = call_arguments(expression, "Qt.rgba") {
        let args = split_arguments(inner);
        if args.len() != 4 {
            return Err("Qt.rgba expects 4 arguments".into());
        }
        return Ok(Value::Color(Color::new(
            eval_number(args[0], env)?.clamp(0.0, 1.0),
            eval_number(args[1], env)?.clamp(0.0, 1.0),
            eval_number(args[2], env)?.clamp(0.0, 1.0),
            eval_number(args[3], env)?.clamp(0.0, 1.0),
        )));
    }

    if let Some(inner) = call_arguments(expression, "Qt.tint") {
        let args = split_arguments(inner);
        if args.len() != 2 {
            return Err("Qt.tint expects 2 arguments".into());
        }
        let base = eval_color(args[0], env)?;
        let tint = eval_color(args[1], env)?;
        return Ok(Value::Color(composite(tint, base)));
    }

    if expression == "null" {
        return Ok(Value::Null);
    }
    if expression == "true" {
        return Ok(Value::Bool(true));
    }
    if expression == "false" {
        return Ok(Value::Bool(false));
    }
    if expression.starts_with('"') {
        return parse_color_string(expression).map(Value::Color);
    }
    if expression.starts_with("Gradient") {
        return parse_gradient(expression, env).map(Value::Gradient);
    }
    if let Some(value) = env.get(expression) {
        return Ok(value.clone());
    }
    if expression.chars().all(|ch| {
        ch.is_ascii_digit() || matches!(ch, '.' | '-' | '+' | '*' | '/' | '(' | ')' | ' ')
    }) && expression.chars().any(|ch| ch.is_ascii_digit())
    {
        return Ok(Value::Number(eval_number(expression, env)?));
    }
    Err(format!("unsupported expression: {expression}"))
}

/// Returns the text inside `name(...)` when the whole expression is that call.
fn call_arguments<'a>(expression: &'a str, name: &str) -> Option<&'a str> {
    let rest = expression.strip_prefix(name)?.trim_start();
    let rest = rest.strip_prefix('(')?;
    let rest = rest.strip_suffix(')')?;
    Some(rest)
}

fn split_arguments(arguments: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut depth = 0i32;
    let mut in_string = false;
    let mut start = 0;
    for (index, ch) in arguments.char_indices() {
        match ch {
            '"' => in_string = !in_string,
            '(' if !in_string => depth += 1,
            ')' if !in_string => depth -= 1,
            ',' if !in_string && depth == 0 => {
                parts.push(arguments[start..index].trim());
                start = index + 1;
            }
            _ => {}
        }
    }
    parts.push(arguments[start..].trim());
    parts
}

fn eval_color(expression: &str, env: &HashMap<String, Value>) -> Result<Color, String> {
    match eval(expression, env)? {
        Value::Color(color) => Ok(color),
        _ => Err(format!("expected a colour: {expression}")),
    }
}

fn eval_number(expression: &str, env: &HashMap<String, Value>) -> Result<f32, String> {
    let trimmed = expression.trim();
    if let Some((base, component)) = trimmed
        .rsplit_once('.')
        .filter(|(base, _)| env.contains_key(*base))
    {
        return color_component(base, component, env);
    }
    match env.get(trimmed) {
        Some(Value::Number(number)) => return Ok(*number),
        Some(Value::Color(_)) | Some(Value::Bool(_)) | Some(Value::Gradient(_)) | None => {}
        Some(Value::Null) => {}
    }
    let mut parser = NumberParser::new(expression);
    let value = parser.parse_expression()?;
    parser.skip_whitespace();
    if parser.position != parser.bytes.len() {
        return Err(format!("trailing input in number: {expression}"));
    }
    Ok(value)
}

fn color_component(
    base: &str,
    component: &str,
    env: &HashMap<String, Value>,
) -> Result<f32, String> {
    let Some(Value::Color(color)) = env.get(base) else {
        return Err(format!("unknown colour {base}"));
    };
    match component {
        "r" => Ok(color.r),
        "g" => Ok(color.g),
        "b" => Ok(color.b),
        "a" => Ok(color.a),
        _ => Err(format!("unknown colour component {component}")),
    }
}

fn composite(top: Color, bottom: Color) -> Color {
    let alpha = top.a + bottom.a * (1.0 - top.a);
    if alpha <= f32::EPSILON {
        return Color::new(0.0, 0.0, 0.0, 0.0);
    }
    Color {
        r: (top.r * top.a + bottom.r * bottom.a * (1.0 - top.a)) / alpha,
        g: (top.g * top.a + bottom.g * bottom.a * (1.0 - top.a)) / alpha,
        b: (top.b * top.a + bottom.b * bottom.a * (1.0 - top.a)) / alpha,
        a: alpha,
    }
}

fn parse_color_string(expression: &str) -> Result<Color, String> {
    let text = expression.trim().trim_matches('"');
    if let Some(hex) = text.strip_prefix('#') {
        let value = u32::from_str_radix(hex, 16).map_err(|_| format!("bad colour {text}"))?;
        return match hex.len() {
            6 => Ok(Color::hex(value, 1.0)),
            8 => {
                let alpha = ((value >> 24) & 0xff) as f32 / 255.0;
                Ok(Color::hex(value & 0xffffff, alpha))
            }
            _ => Err(format!("bad colour {text}")),
        };
    }
    match text.to_ascii_lowercase().as_str() {
        "white" => Ok(Color::new(1.0, 1.0, 1.0, 1.0)),
        "black" => Ok(Color::new(0.0, 0.0, 0.0, 1.0)),
        "transparent" => Ok(Color::new(0.0, 0.0, 0.0, 0.0)),
        _ => Err(format!("unknown named colour {text}")),
    }
}

fn parse_gradient(
    expression: &str,
    env: &HashMap<String, Value>,
) -> Result<Vec<(f32, Color)>, String> {
    let mut stops = Vec::new();
    let mut cursor = 0;
    while let Some(found) = expression[cursor..].find("GradientStop") {
        let block_start = cursor + found;
        let Some(open) = expression[block_start..].find('{') else {
            break;
        };
        let open = block_start + open;
        let Some(close) = matching_brace(expression, open) else {
            break;
        };
        let inner = &expression[open + 1..close];
        let mut position = 0.0;
        let mut color = None;
        for statement in inner.split(';') {
            let statement = statement.trim();
            if let Some(value) = statement.strip_prefix("position:") {
                position = eval_number(value, env).unwrap_or(0.0);
            } else if let Some(value) = statement.strip_prefix("color:") {
                color = eval_color(value, env).ok();
            }
        }
        if let Some(color) = color {
            stops.push((position, color));
        }
        cursor = close + 1;
    }
    if stops.is_empty() {
        return Err("gradient without stops".into());
    }
    stops.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
    Ok(stops)
}

fn matching_brace(text: &str, open: usize) -> Option<usize> {
    let mut depth = 0i32;
    for (offset, ch) in text[open..].char_indices() {
        match ch {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(open + offset);
                }
            }
            _ => {}
        }
    }
    None
}

struct NumberParser<'a> {
    bytes: &'a [u8],
    position: usize,
}

impl<'a> NumberParser<'a> {
    fn new(text: &'a str) -> Self {
        NumberParser {
            bytes: text.as_bytes(),
            position: 0,
        }
    }

    fn skip_whitespace(&mut self) {
        while self
            .bytes
            .get(self.position)
            .is_some_and(|byte| byte.is_ascii_whitespace())
        {
            self.position += 1;
        }
    }

    fn parse_expression(&mut self) -> Result<f32, String> {
        let mut value = self.parse_term()?;
        loop {
            self.skip_whitespace();
            match self.bytes.get(self.position) {
                Some(b'+') => {
                    self.position += 1;
                    value += self.parse_term()?;
                }
                Some(b'-') => {
                    self.position += 1;
                    value -= self.parse_term()?;
                }
                _ => return Ok(value),
            }
        }
    }

    fn parse_term(&mut self) -> Result<f32, String> {
        let mut value = self.parse_factor()?;
        loop {
            self.skip_whitespace();
            match self.bytes.get(self.position) {
                Some(b'*') => {
                    self.position += 1;
                    value *= self.parse_factor()?;
                }
                Some(b'/') => {
                    self.position += 1;
                    value /= self.parse_factor()?;
                }
                _ => return Ok(value),
            }
        }
    }

    fn parse_factor(&mut self) -> Result<f32, String> {
        self.skip_whitespace();
        match self.bytes.get(self.position) {
            Some(b'-') => {
                self.position += 1;
                Ok(-self.parse_factor()?)
            }
            Some(b'+') => {
                self.position += 1;
                self.parse_factor()
            }
            Some(b'(') => {
                self.position += 1;
                let value = self.parse_expression()?;
                self.skip_whitespace();
                if self.bytes.get(self.position) == Some(&b')') {
                    self.position += 1;
                    Ok(value)
                } else {
                    Err("missing )".into())
                }
            }
            _ => self.parse_number(),
        }
    }

    fn parse_number(&mut self) -> Result<f32, String> {
        let start = self.position;
        let mut seen_digit = false;
        let mut seen_dot = false;
        while let Some(byte) = self.bytes.get(self.position) {
            match byte {
                b'0'..=b'9' => {
                    seen_digit = true;
                    self.position += 1;
                }
                b'.' if !seen_dot => {
                    seen_dot = true;
                    self.position += 1;
                }
                _ => break,
            }
        }
        if !seen_digit {
            return Err("expected a number".into());
        }
        let text = std::str::from_utf8(&self.bytes[start..self.position]).unwrap_or("");
        text.parse::<f32>()
            .map_err(|_| format!("bad number {text}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const UNTHEMED: &str = r##"
import QtQuick
QtObject {
  property bool translucent: false
  property color text: "white"
  property color accent: "#CBA6F7"
  property color surface: "#1D1D1D"
  property color border: "#3D3D3D"
  property color panelSurface: surface
  property color panelBorder: Qt.alpha(border, 0.8)
  property Gradient panelGradient: null
  property color controlFill: Qt.rgba(1, 1, 1, 0.05)
  property color rowHover: Qt.rgba(1, 1, 1, 0.06)
  property color drawerRowHover: rowHover
  property color outline: Qt.rgba(1, 1, 1, 0.10)
  property color todayFill: "#D1C9FF"
}
"##;

    const DAYLIGHT: &str = r##"
import QtQuick
Unthemed {
  translucent: true
  panelSurface: Qt.alpha("#202020", 0.8)
  panelBorder: Qt.alpha("#2F2F2F", 0.8)
  todayFill: accent
  drawerRowHover: Qt.rgba(1, 1, 1, 0.10)
}
"##;

    fn sources(theme: &str) -> Vec<String> {
        let mut list = vec![UNTHEMED.to_string(), DAYLIGHT.to_string()];
        list.push(theme.to_string());
        list
    }

    #[test]
    fn inherited_palette_resolves_references_and_functions() {
        let theme = r##"
import QtQuick
Daylight {
  panelGradient: Gradient {
    GradientStop { position: 0; color: Qt.alpha("#1B1B33", 0.9) }
    GradientStop { position: 1; color: Qt.alpha("#AD87A8", 0.9) }
  }
  panelBorder: "#453A55"
  drawerRowHover: Qt.alpha("#F0D7FF", 0.1)
}
"##;
        let palette = palette_from_sources(&sources(theme)).unwrap();
        assert_eq!(palette.text, Color::new(1.0, 1.0, 1.0, 1.0));
        assert_eq!(palette.panel_surface.a, 0.8);
        assert_eq!(palette.panel_surface.rgb(), (32, 32, 32));
        assert_eq!(palette.panel_border.rgb(), (69, 58, 85));
        assert_eq!(palette.panel_gradient_top.rgb(), (27, 27, 51));
        assert!((palette.panel_gradient_top.a - 0.9).abs() < 0.001);
        // Daylight maps todayFill to the inherited accent.
        assert_eq!(palette.today_fill.rgb(), (203, 166, 247));
        assert!((palette.drawer_row_hover.a - 0.1).abs() < 0.001);
        assert!((palette.control_fill.a - 0.05).abs() < 0.001);
        assert!((palette.outline.a - 0.10).abs() < 0.001);
    }

    #[test]
    fn missing_panel_gradient_uses_panel_surface() {
        let palette = palette_from_sources(&sources("Daylight { }")).unwrap();
        assert_eq!(palette.panel_gradient_top, palette.panel_surface);
    }

    #[test]
    fn number_parser_handles_arithmetic() {
        let env = HashMap::new();
        assert_eq!(eval_number("38 / 255", &env).unwrap(), 38.0 / 255.0);
        assert_eq!(eval_number("(1 + 2) * 3 / 2", &env).unwrap(), 4.5);
        assert_eq!(eval_number(".5", &env).unwrap(), 0.5);
        assert_eq!(eval_number("-2 + 1", &env).unwrap(), -1.0);
    }

    #[test]
    fn qt_rgba_and_alpha() {
        let mut env = HashMap::new();
        env.insert("base".into(), Value::Color(Color::hex(0x202020, 1.0)));
        let color = eval_color("Qt.rgba(38 / 255, 0.5, 1, 0.06)", &env).unwrap();
        assert!((color.r - 38.0 / 255.0).abs() < 0.001);
        assert_eq!(color.g, 0.5);
        assert_eq!(color.b, 1.0);
        assert_eq!(color.a, 0.06);

        let alpha = eval_color("Qt.alpha(base, 0.45)", &env).unwrap();
        assert_eq!(alpha.rgb(), (32, 32, 32));
        assert_eq!(alpha.a, 0.45);
    }

    #[test]
    fn broken_source_falls_back_at_the_caller() {
        let mut env = HashMap::new();
        apply_source(
            "QtObject { property color text: Qt.alpha(unknown, 0.5) }",
            &mut env,
        )
        .unwrap();
        assert!(Palette::from_env(&env).is_err());
    }

    #[test]
    fn baked_wisteria_matches_qt_mirror() {
        let palette = Palette::wisteria();
        assert_eq!(palette.panel_surface.rgb(), (32, 32, 32));
        assert_eq!(palette.panel_gradient_top.rgb(), (27, 27, 51));
        assert_eq!(palette.today_fill.rgb(), (209, 201, 255));
        assert_eq!(palette.panel_border.rgb(), (69, 58, 85));
    }

    #[test]
    fn title_case_preserves_rest() {
        assert_eq!(title_case("wisteria"), "Wisteria");
        assert_eq!(title_case("unthemed"), "Unthemed");
        assert_eq!(title_case(""), "");
    }
}
