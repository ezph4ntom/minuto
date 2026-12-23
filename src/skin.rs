//! Reads the `.ini` files that describe a widget.

use windows::Win32::Foundation::SYSTEMTIME;

pub type Color = [f32; 4]; // straight RGBA, 0..=1

pub struct Skin {
    pub width: i32,
    pub height: i32,
    pub meters: Vec<Meter>,
    pub measures: Vec<Measure>,
    pub menu: Vec<Choice>,
}

/// A variable that the right-click menu can change.
pub struct Choice {
    pub name: String,
    pub options: Vec<(String, String)>, // what the menu says, and the value
    pub chosen: Option<usize>,
}

/// Where a value comes from.
pub struct Measure {
    pub name: String,
    pub source: Source,
    pub update: u32, // seconds, for values that are sampled or fetched
}

pub enum Source {
    Time { format: String, zone: Option<String> },
    Cpu,
    Memory,
    Disk(String),
    Countdown(i64), // the date, in days since 1970-01-01
    Weather { latitude: f32, longitude: f32, format: String },
}

pub enum Meter {
    Image { area: [f32; 4], color: Color }, // x, y, w, h
    Text(Text),
    Bar { area: [f32; 4], color: Color, back: Color, measure: usize },
    Calendar(Calendar),
}

pub struct Font {
    pub face: String,
    pub weight: i32,
    pub size: f32, // points
    pub color: Color,
    pub antialias: bool,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Align {
    Left,
    Center,
    Right,
}

pub struct Text {
    pub template: String, // %1 is the measure's value
    pub measure: Option<usize>,
    pub x: f32,
    pub y: f32,
    pub align: Align,
    pub font: Font,
    pub matrix: [f32; 6],
    pub glass: bool, // see-through, with a lit edge
}

/// This month as a grid: a row of day names, then the days. (x, y) is the top left corner.
pub struct Calendar {
    pub x: f32,
    pub y: f32,
    pub cell: (f32, f32),
    pub font: Font,
    pub today: Color,
    pub today_text: Color,
    pub week_start: u16, // 0 Sunday, 1 Monday
    pub days: Vec<String>,
}

pub type Pairs = Vec<(String, String)>; // lower-cased key, raw value

impl Skin {
    pub fn parse(bytes: &[u8]) -> Result<Skin, String> {
        let sections = read_sections(bytes)?;
        let mut vars = Pairs::new();
        for (key, value) in sections.iter().filter(|s| s.0 == "variables").flat_map(|s| &s.1) {
            let value = expand(value, &vars);
            vars.push((key.clone(), value));
        }

        let mut skin = Skin { width: 0, height: 0, meters: Vec::new(), measures: Vec::new(), menu: Vec::new() };
        for (key, text) in sections.iter().filter(|s| s.0 == "menu").flat_map(|s| &s.1) {
            skin.menu.push(choice(key, text, &vars).map_err(|e| format!("[Menu] {key}: {e}"))?);
        }
        for (name, pairs) in &sections {
            let s = Section { name, pairs, vars: &vars };
            let meter = match s.get("Meter").unwrap_or_default().to_lowercase().as_str() {
                "image" => {
                    let [x, y, w, h] = s.area()?;
                    skin.width = skin.width.max((x + w).ceil() as i32);
                    skin.height = skin.height.max((y + h).ceil() as i32);
                    Meter::Image { area: [x, y, w, h], color: s.color("SolidColor")? }
                }
                "string" => {
                    let measure = match s.get("MeasureName") {
                        Some(m) => Some(skin.measure(&sections, &vars, name, &m)?),
                        None => None,
                    };
                    let template = s.get("Text").or(measure.map(|_| "%1".into()));
                    let align = s.need("StringAlign")?;
                    Meter::Text(Text {
                        template: template.ok_or(format!("[{name}] needs MeasureName or Text"))?,
                        measure,
                        x: s.num("X")?,
                        y: s.num("Y")?,
                        align: match align.to_lowercase().as_str() {
                            "leftcenter" => Align::Left,
                            "centercenter" => Align::Center,
                            "rightcenter" => Align::Right,
                            _ => return Err(s.fail("StringAlign", format!("\"{align}\" is not supported (known: LeftCenter, CenterCenter, RightCenter)"))),
                        },
                        font: s.font()?,
                        matrix: match s.get("TransformationMatrix") {
                            Some(m) => parse_matrix(&m).map_err(|e| s.fail("TransformationMatrix", e))?,
                            None => [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
                        },
                        glass: s.num_or("Glass", 0.0)? != 0.0,
                    })
                }
                "bar" => Meter::Bar {
                    area: s.area()?,
                    color: s.color("BarColor")?,
                    back: s.color_or("SolidColor", [0.0; 4])?,
                    measure: skin.measure(&sections, &vars, name, &s.need("MeasureName")?)?,
                },
                "calendar" => {
                    let week_start = s.num_or("WeekStart", 1.0)?;
                    if week_start != 0.0 && week_start != 1.0 {
                        return Err(s.fail("WeekStart", "use 0 for Sunday or 1 for Monday"));
                    }
                    let week_start = week_start as u16;
                    let names = ["Su", "Mo", "Tu", "We", "Th", "Fr", "Sa"];
                    let days: Vec<String> = match s.get("Days") {
                        Some(d) => d.split(',').map(|d| d.trim().to_string()).collect(),
                        None => (0..7).map(|i| names[(i + week_start as usize) % 7].to_string()).collect(),
                    };
                    if days.len() != 7 {
                        return Err(s.fail("Days", "needs 7 names, separated by commas"));
                    }
                    let font = s.font()?;
                    Meter::Calendar(Calendar {
                        x: s.num_or("X", 0.0)?,
                        y: s.num_or("Y", 0.0)?,
                        cell: (s.num("W")?, s.num("H")?),
                        today: s.color_or("TodayColor", [0.0; 4])?,
                        today_text: s.color_or("TodayFontColor", font.color)?,
                        font,
                        week_start,
                        days,
                    })
                }
                _ => continue,
            };
            skin.meters.push(meter);
        }
        if !(1..=8192).contains(&skin.width) || !(1..=8192).contains(&skin.height) {
            return Err("no Meter=Image with W and H between 1 and 8192".into());
        }
        Ok(skin)
    }

    /// The index of the measure called `wanted`, which is read the first time a meter asks for it.
    fn measure(&mut self, sections: &[(String, Pairs)], vars: &Pairs, meter: &str, wanted: &str) -> Result<usize, String> {
        let key = wanted.to_lowercase();
        if let Some(i) = self.measures.iter().position(|m| m.name == key) {
            return Ok(i);
        }
        let (name, pairs) = sections
            .iter()
            .find(|(n, p)| *n == key && lookup(p, "Measure").is_some())
            .ok_or(format!("[{meter}] MeasureName={wanted}: there is no such Measure"))?;
        let s = Section { name, pairs, vars };
        let kind = s.need("Measure")?;
        let (source, update) = match kind.to_lowercase().as_str() {
            "time" => {
                let format = s.need("Format")?;
                let any_day = SYSTEMTIME { wMonth: 1, ..Default::default() };
                format_time(&format, &any_day).map_err(|e| s.fail("Format", e))?;
                (Source::Time { format, zone: s.get("TimeZone") }, 60)
            }
            "cpu" => (Source::Cpu, 2),
            "memory" => (Source::Memory, 2),
            "disk" => (Source::Disk(s.get("Drive").unwrap_or("C:".into())), 60),
            "countdown" => (Source::Countdown(parse_date(&s.need("Date")?).map_err(|e| s.fail("Date", e))?), 60),
            "weather" => {
                let format = s.get("Format").unwrap_or("%I %T°".into());
                weather_text(&format, None).map_err(|e| s.fail("Format", e))?;
                (Source::Weather { latitude: s.num("Latitude")?, longitude: s.num("Longitude")?, format }, 1800)
            }
            _ => {
                let known = "known: Time, CPU, Memory, Disk, Countdown, Weather";
                return Err(s.fail("Measure", format!("\"{kind}\" is not supported ({known})")));
            }
        };
        let update = s.num_or("Update", update as f32)?;
        if update < 1.0 {
            return Err(s.fail("Update", "must be at least 1 second"));
        }
        self.measures.push(Measure { name: key, source, update: update as u32 });
        Ok(self.measures.len() - 1)
    }
}

/// Reads `Name: value | Name: value`, the choices for the variable `key`.
fn choice(key: &str, text: &str, vars: &Pairs) -> Result<Choice, String> {
    let now = lookup(vars, key).ok_or("there is no such variable")?;
    let pair = |o: &str| o.split_once(':').map(|(name, value)| (name.trim().to_string(), value.trim().to_string()));
    let options: Option<Vec<_>> = text.split('|').map(pair).collect();
    let options = options.ok_or("write each choice as Name: value, with | between them")?;
    let chosen = options.iter().position(|(_, value)| value == now);
    Ok(Choice { name: key[..1].to_uppercase() + &key[1..], options, chosen })
}

/// One section's keys, with the variables filled in.
struct Section<'a> {
    name: &'a str,
    pairs: &'a Pairs,
    vars: &'a Pairs,
}

impl Section<'_> {
    fn get(&self, key: &str) -> Option<String> {
        lookup(self.pairs, key).map(|v| expand(v, self.vars))
    }

    fn need(&self, key: &str) -> Result<String, String> {
        self.get(key).ok_or(format!("[{}] {key} is missing", self.name))
    }

    fn fail(&self, key: &str, e: impl std::fmt::Display) -> String {
        format!("[{}] {key}: {e}", self.name)
    }

    fn num(&self, key: &str) -> Result<f32, String> {
        number(&self.need(key)?).map_err(|e| self.fail(key, e))
    }

    fn num_or(&self, key: &str, default: f32) -> Result<f32, String> {
        if self.get(key).is_some() { self.num(key) } else { Ok(default) }
    }

    fn color(&self, key: &str) -> Result<Color, String> {
        parse_color(&self.need(key)?).map_err(|e| self.fail(key, e))
    }

    fn color_or(&self, key: &str, default: Color) -> Result<Color, String> {
        if self.get(key).is_some() { self.color(key) } else { Ok(default) }
    }

    fn area(&self) -> Result<[f32; 4], String> {
        Ok([self.num_or("X", 0.0)?, self.num_or("Y", 0.0)?, self.num("W")?, self.num("H")?])
    }

    fn font(&self) -> Result<Font, String> {
        Ok(Font {
            face: self.need("FontFace")?,
            weight: self.num_or("FontWeight", 400.0)? as i32,
            size: self.num("FontSize")?,
            color: self.color("FontColor")?,
            antialias: self.num_or("AntiAlias", 0.0)? != 0.0,
        })
    }
}

pub fn read_sections(bytes: &[u8]) -> Result<Vec<(String, Pairs)>, String> {
    let text = str::from_utf8(bytes).map_err(|_| "the file is not UTF-8 text".to_string())?;
    let mut sections: Vec<(String, Pairs)> = Vec::new();
    for (i, line) in text.trim_start_matches('\u{feff}').lines().enumerate() {
        let line = line.trim();
        if line.starts_with(';') {
            continue;
        }
        if let Some(rest) = line.strip_prefix('[') {
            let name = rest.strip_suffix(']').ok_or(format!("line {}: section without \"]\"", i + 1))?;
            sections.push((name.trim().to_lowercase(), Pairs::new()));
        } else if let (Some((key, value)), Some(section)) = (line.split_once('='), sections.last_mut()) {
            section.1.push((key.trim().to_lowercase(), value.trim().to_string()));
        }
    }
    Ok(sections)
}

pub fn lookup<'a>(pairs: &'a Pairs, key: &str) -> Option<&'a str> {
    pairs.iter().find(|(k, _)| k.eq_ignore_ascii_case(key)).map(|(_, v)| v.as_str())
}

/// Replaces `#Name#`. Unknown names, such as the `#d` in a date format, stay as they are.
fn expand(text: &str, vars: &Pairs) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some((before, after)) = rest.split_once('#') {
        out.push_str(before);
        let known = after.split_once('#').and_then(|(name, tail)| Some((lookup(vars, name)?, tail)));
        rest = match known {
            Some((value, tail)) => {
                out.push_str(value);
                tail
            }
            None => {
                out.push('#');
                after
            }
        };
    }
    out + rest
}

/// A plain number, or arithmetic if it is in parentheses.
fn number(text: &str) -> Result<f32, String> {
    let value = if text.starts_with('(') {
        let tokens: Vec<char> = text.chars().filter(|c| !c.is_whitespace()).collect();
        let mut pos = 0;
        sum(&tokens, &mut pos).filter(|_| pos == tokens.len())
    } else {
        text.parse().ok()
    };
    value.map(|v: f64| v as f32).filter(|v| v.is_finite()).ok_or(format!("\"{text}\" is not a number"))
}

fn sum(s: &[char], pos: &mut usize) -> Option<f64> {
    let mut value = product(s, pos)?;
    while let Some(op @ ('+' | '-')) = s.get(*pos) {
        *pos += 1;
        let right = product(s, pos)?;
        value += if *op == '+' { right } else { -right };
    }
    Some(value)
}

fn product(s: &[char], pos: &mut usize) -> Option<f64> {
    let mut value = factor(s, pos)?;
    while let Some(op @ ('*' | '/')) = s.get(*pos) {
        *pos += 1;
        let right = factor(s, pos)?;
        value = if *op == '*' { value * right } else { value / right };
    }
    Some(value)
}

fn factor(s: &[char], pos: &mut usize) -> Option<f64> {
    let first = *s.get(*pos)?;
    if matches!(first, '-' | '+') {
        *pos += 1;
        let value = factor(s, pos)?;
        return Some(if first == '-' { -value } else { value });
    }
    if first == '(' {
        *pos += 1;
        let value = sum(s, pos)?;
        (s.get(*pos) == Some(&')')).then(|| *pos += 1)?;
        return Some(value);
    }
    let digits: String = s[*pos..].iter().take_while(|c| c.is_ascii_digit() || **c == '.').collect();
    *pos += digits.len();
    digits.parse().ok()
}

fn parse_color(text: &str) -> Result<Color, String> {
    let parts = text.split(',').map(|p| number(p.trim())).collect::<Result<Vec<_>, _>>()?;
    let channel = |i: usize| (parts[i] / 255.0).clamp(0.0, 1.0);
    match parts.len() {
        3 => Ok([channel(0), channel(1), channel(2), 1.0]),
        4 => Ok([channel(0), channel(1), channel(2), channel(3)]),
        _ => Err(format!("\"{text}\" is not R,G,B or R,G,B,A")),
    }
}

fn parse_matrix(text: &str) -> Result<[f32; 6], String> {
    let parts = text.split(';').map(|p| number(p.trim())).collect::<Result<Vec<_>, _>>()?;
    parts.try_into().map_err(|_| format!("\"{text}\" does not have 6 values"))
}

/// Supports the codes below. %S is the only one that changes more than once a minute.
pub fn format_time(format: &str, t: &SYSTEMTIME) -> Result<String, String> {
    const DAYS: [&str; 7] = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];
    const MONTHS: [&str; 12] = [
        "January", "February", "March", "April", "May", "June", "July", "August", "September", "October",
        "November", "December",
    ];
    let mut out = String::new();
    let mut rest = format;
    while let Some((before, code)) = rest.split_once('%') {
        out.push_str(before);
        let (text, length) = match code.as_bytes() {
            [b'H', ..] => (format!("{:02}", t.wHour), 1),
            [b'M', ..] => (format!("{:02}", t.wMinute), 1),
            [b'S', ..] => (format!("{:02}", t.wSecond), 1),
            [b'A', ..] => (DAYS[t.wDayOfWeek as usize % 7].into(), 1),
            [b'B', ..] => (MONTHS[(t.wMonth as usize + 11) % 12].into(), 1),
            [b'a', ..] => (DAYS[t.wDayOfWeek as usize % 7][..3].into(), 1),
            [b'b', ..] => (MONTHS[(t.wMonth as usize + 11) % 12][..3].into(), 1),
            [b'#', b'H', ..] => (t.wHour.to_string(), 2),
            [b'Y', ..] => (t.wYear.to_string(), 1),
            [b'#', b'd', ..] => (t.wDay.to_string(), 2),
            _ => return Err(format!("unsupported code in \"{format}\" (known: %H %#H %M %S %A %a %B %b %Y %#d)")),
        };
        out.push_str(&text);
        rest = &code[length..];
    }
    Ok(out + rest)
}

/// %T is the temperature, rounded, and %I a symbol for the sky. Without a forecast, both are "–".
pub fn weather_text(format: &str, now: Option<(f64, i32, bool)>) -> Result<String, String> {
    let mut out = String::new();
    let mut rest = format;
    while let Some((before, code)) = rest.split_once('%') {
        out.push_str(before);
        let text = match (code.as_bytes().first(), now) {
            (Some(b'T' | b'I'), None) => "–".to_string(),
            (Some(b'T'), Some((temperature, ..))) => (temperature.round() as i64).to_string(),
            (Some(b'I'), Some((_, code, day))) => sky(code, day).to_string(),
            _ => return Err(format!("unsupported code in \"{format}\" (known: %T %I)")),
        };
        out.push_str(&text);
        rest = &code[1..];
    }
    Ok(out + rest)
}

/// The WMO weather codes, grouped.
fn sky(code: i32, day: bool) -> &'static str {
    match code {
        0 | 1 if day => "☀",
        0 | 1 => "☾",
        2 if day => "⛅",
        2 | 3 => "☁",
        45 | 48 => "🌫",
        71..=77 | 85 | 86 => "❄",
        95..=99 => "⛈",
        _ => "🌧",
    }
}

/// Days since 1970-01-01.
pub fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
    era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468
}

pub fn days_in_month(year: i64, month: i64) -> i64 {
    days_from_civil(year + month / 12, month % 12 + 1, 1) - days_from_civil(year, month, 1)
}

fn parse_date(text: &str) -> Result<i64, String> {
    let bad = || format!("\"{text}\" is not a date like 2027-01-31");
    let parts: Vec<i64> = text.split('-').map(|p| p.trim().parse().map_err(|_| bad())).collect::<Result<_, _>>()?;
    match parts[..] {
        [y, m, d] if (1..=12).contains(&m) && d >= 1 && d <= days_in_month(y, m) => Ok(days_from_civil(y, m, d)),
        _ => Err(bad()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Like Escuro.ini, after a section that must be ignored.
    const ESCURO: &str = r##"[Settings]
Update=1000
AccurateText=1
; Duplo clique troca de versao.
OnRefreshAction=[!ZPos "-2"]
DefaultWindowX=740
DefaultWindowY=175
LeftMouseDoubleClickAction=[!ActivateConfig "#CURRENTCONFIG#" "Claro.ini"]

[Metadata]
Name=Relogio Escuro

[Variables]
Cor=20,28,36,225
; EscalaX=1.3  stretched bem visivel (1 = normal)
EscalaX=1.15
EscalaY=1.05

[MedidaHora]
Measure=Time
Format=%H:%M

[MedidaData]
Measure=Time
Format=%A, %#d %B

[Fundo]
Meter=Image
SolidColor=0,0,0,1
W=600
H=215

[Hora]
Meter=String
MeasureName=MedidaHora
X=300
Y=82
StringAlign=CenterCenter
FontFace=Segoe UI
FontWeight=700
FontSize=120
FontColor=#Cor#
AntiAlias=1
; Para tirar o stretched, poe ; no inicio da linha abaixo
TransformationMatrix=#EscalaX#;0;0;#EscalaY#;(300*(1-#EscalaX#));(143*(1-#EscalaY#))

[Data]
Meter=String
MeasureName=MedidaData
X=300
Y=182
StringAlign=CenterCenter
FontFace=Segoe UI
FontWeight=400
FontSize=20
FontColor=#Cor#
AntiAlias=1
"##;

    fn parse(text: &str) -> Skin {
        Skin::parse(text.as_bytes()).unwrap_or_else(|e| panic!("{e}"))
    }

    fn texts(skin: &Skin) -> Vec<&Text> {
        skin.meters.iter().filter_map(|m| if let Meter::Text(t) = m { Some(t) } else { None }).collect()
    }

    fn near(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-3
    }

    fn check_escuro(skin: &Skin) {
        assert_eq!((skin.width, skin.height, skin.meters.len()), (600, 215, 3));
        let Meter::Image { area, color } = &skin.meters[0] else { panic!("background is not first") };
        assert_eq!(*area, [0.0, 0.0, 600.0, 215.0]);
        assert_eq!(*color, [0.0, 0.0, 0.0, 1.0 / 255.0]);

        let t = texts(skin);
        let format = |t: &Text| match &skin.measures[t.measure.unwrap()].source {
            Source::Time { format, zone: None } => format.clone(),
            _ => panic!("not a local time"),
        };
        assert_eq!((format(t[0]).as_str(), format(t[1]).as_str()), ("%H:%M", "%A, %#d %B"));
        assert!(t.iter().all(|t| t.template == "%1" && t.align == Align::Center));
        assert_eq!((t[0].x, t[0].y, t[1].x, t[1].y), (300.0, 82.0, 300.0, 182.0));
        let (f0, f1) = (&t[0].font, &t[1].font);
        assert_eq!((f0.face.as_str(), f0.weight, f0.size), ("Segoe UI", 700, 120.0));
        assert_eq!((f1.face.as_str(), f1.weight, f1.size), ("Segoe UI", 400, 20.0));
        assert_eq!(f0.color, [20.0 / 255.0, 28.0 / 255.0, 36.0 / 255.0, 225.0 / 255.0]);
        assert!(f0.antialias && f1.antialias);
        let want = [1.15, 0.0, 0.0, 1.05, -45.0, -7.15];
        assert!(t[0].matrix.iter().zip(want).all(|(a, b)| near(*a, b)), "{:?}", t[0].matrix);
        assert_eq!(t[1].matrix, [1.0, 0.0, 0.0, 1.0, 0.0, 0.0]);
    }

    #[test]
    fn lf_crlf_and_bom() {
        let crlf = ESCURO.replace('\n', "\r\n");
        check_escuro(&parse(ESCURO));
        check_escuro(&parse(&crlf));
        check_escuro(&parse(&format!("\u{feff}{ESCURO}")));
        check_escuro(&parse(&format!("\u{feff}{crlf}")));
    }

    #[test]
    fn real_files_load() {
        let example = concat!(env!("CARGO_MANIFEST_DIR"), r"\example\Minuto");
        let installed = crate::folder();
        let mut count = 0;
        // The examples must be there. The installed folder only exists once it is installed.
        for root in [example, &installed].into_iter().filter(|r| *r == example || std::fs::exists(r).unwrap()) {
            for widget in std::fs::read_dir(root).unwrap().flatten().filter(|e| e.path().is_dir()) {
                for file in std::fs::read_dir(widget.path()).unwrap().flatten() {
                    let path = file.path();
                    let skin = Skin::parse(&std::fs::read(&path).unwrap()).unwrap_or_else(|e| panic!("{path:?}: {e}"));
                    assert!(!skin.meters.is_empty(), "{path:?}");
                    count += 1;
                }
            }
        }
        assert!(count >= 12, "{count}");
    }

    #[test]
    fn variant_colors() {
        let claro = ESCURO.replace("Cor=20,28,36,225", "Cor=255,255,255,235");
        assert_eq!(texts(&parse(&claro))[0].font.color, [1.0, 1.0, 1.0, 235.0 / 255.0]);
    }

    #[test]
    fn escala_changes_the_stretch() {
        let skin = parse(&ESCURO.replace("\nEscalaX=1.15", "\nEscalaX=1.3"));
        let m = texts(&skin)[0].matrix;
        assert!(near(m[0], 1.3) && near(m[4], -90.0), "{m:?}");
    }

    #[test]
    fn menu_choices() {
        let file = |menu: &str| format!("[Variables]\nCor=1,2,3\n[F]\nMeter=Image\nW=1\nH=1\nSolidColor=0,0,0\n[Menu]\n{menu}");
        let skin = Skin::parse(file("Cor=Preto: 0,0,0 | Azul: 1,2,3").as_bytes()).unwrap();
        let c = &skin.menu[0];
        assert_eq!((c.name.as_str(), c.chosen, c.options.len()), ("Cor", Some(1), 2));
        assert_eq!(c.options[0], ("Preto".into(), "0,0,0".into()));
        for (menu, error) in [("Nada=A: 1", "no such variable"), ("Cor=A", "Name: value")] {
            assert!(Skin::parse(file(menu).as_bytes()).err().unwrap().contains(error));
        }
    }

    #[test]
    fn commented_matrix_means_no_stretch() {
        let skin = parse(&ESCURO.replace("\nTransformationMatrix", "\n;TransformationMatrix"));
        assert_eq!(texts(&skin)[0].matrix, [1.0, 0.0, 0.0, 1.0, 0.0, 0.0]);
    }

    #[test]
    fn unsupported_content_is_ignored() {
        let more = "[Extra]\nMeasure=CPU\n[Roda]\nMeter=Roundline\nX=abc\nno equals sign\n";
        check_escuro(&parse(&format!("{ESCURO}{more}")));
    }

    #[test]
    fn variables() {
        let vars: Pairs = vec![("cor".into(), "1,2,3".into()), ("escalax".into(), "1.15".into())];
        assert_eq!(expand("#Cor#", &vars), "1,2,3");
        assert_eq!(expand("(300*(1-#EscalaX#));#COR#", &vars), "(300*(1-1.15));1,2,3");
        assert_eq!(expand("%A, %#d %B", &vars), "%A, %#d %B");
        assert_eq!(expand("%#d #Cor# #Nope#", &vars), "%#d 1,2,3 #Nope#");
        assert_eq!(expand("no variables", &vars), "no variables");
    }

    #[test]
    fn arithmetic() {
        for (text, want) in [
            ("600", 600.0),
            ("1.15", 1.15),
            ("-5", -5.0),
            ("(300*(1-1.15))", -45.0),
            ("(143*(1-1.05))", -7.15),
            ("(300 * ( 1 - 1 ))", 0.0),
            ("(2+3*4)", 14.0),
            ("((2+3)*4)", 20.0),
            ("(10-4-3)", 3.0),
            ("(8/4/2)", 1.0),
            ("(-(2+1))", -3.0),
            ("(2*-3)", -6.0),
        ] {
            assert!(number(text).is_ok_and(|v| near(v, want)), "{text} = {:?}", number(text));
        }
        for text in ["", "abc", "1.3 stretched", "(1+", "(1+2", "(1+2))", "()", "(1/0)", "(1..2)", "nan", "#X#"] {
            assert!(number(text).is_err(), "{text} = {:?}", number(text));
        }
    }

    #[test]
    fn time_and_date_formats() {
        let mut t = SYSTEMTIME { wYear: 2026, wMonth: 12, wDayOfWeek: 2, wDay: 1, wHour: 4, wMinute: 5, ..Default::default() };
        assert_eq!(format_time("%H:%M", &t).unwrap(), "04:05");
        assert_eq!(format_time("%A, %#d %B", &t).unwrap(), "Tuesday, 1 December");
        (t.wMonth, t.wDayOfWeek, t.wDay, t.wHour, t.wMinute) = (2, 0, 28, 23, 59);
        assert_eq!(format_time("%H:%M", &t).unwrap(), "23:59");
        assert_eq!(format_time("%A, %#d %B", &t).unwrap(), "Sunday, 28 February");
        (t.wDayOfWeek, t.wHour, t.wMinute) = (6, 0, 0);
        assert_eq!(format_time("%H:%M", &t).unwrap(), "00:00");
        assert_eq!(format_time("%A, %#d %B", &t).unwrap(), "Saturday, 28 February");
        (t.wYear, t.wSecond) = (2027, 7);
        assert_eq!(format_time("%H:%M:%S %Y", &t).unwrap(), "00:00:07 2027");
        (t.wMonth, t.wDay, t.wDayOfWeek, t.wHour, t.wMinute) = (4, 1, 2, 9, 41);
        assert_eq!(format_time("%a %b %#d, %#H:%M", &t).unwrap(), "Tue Apr 1, 9:41");
        for bad in ["%Q", "%", "%#", "%#é", "%é"] {
            assert!(format_time(bad, &t).is_err(), "{bad}");
        }
    }

    #[test]
    fn problems_are_named() {
        for (from, to, want) in [
            ("FontSize=120", "FontSize=big", "[hora] FontSize: \"big\" is not a number"),
            ("FontFace=Segoe UI\nFontWeight=400", "", "[data] FontFace is missing"),
            ("Cor=20,28,36,225", "Cor=20,28", "is not R,G,B"),
            ("Cor=20,28,36,225", "Outra=1", "[hora] FontColor"),
            ("MeasureName=MedidaHora", "MeasureName=Nada", "[hora] MeasureName=Nada"),
            ("Format=%H:%M", "Format=%H:%Q", "[medidahora] Format: unsupported code"),
            ("Measure=Time", "Measure=Rain", "\"Rain\" is not supported"),
            ("(300*(1-#EscalaX#))", "(300*", "[hora] TransformationMatrix"),
            ("#EscalaX#;0;0;", "#EscalaX#;0;", "does not have 6 values"),
            ("[Fundo]", "[Fundo", "line 27: section"),
            ("Meter=Image", "Meter=Nada", "no Meter=Image"),
            ("StringAlign=CenterCenter", "StringAlign=Left", "StringAlign"),
            ("MeasureName=MedidaData", "Nada=1", "[data] needs MeasureName or Text"),
        ] {
            assert!(ESCURO.contains(from), "{from}");
            let e = Skin::parse(ESCURO.replacen(from, to, 1).as_bytes()).err().unwrap_or_default();
            assert!(e.contains(want), "{from} -> {to}: got {e:?}");
        }
        assert!(Skin::parse(&[0xff, 0xfe, b'[', 0]).err().unwrap().contains("UTF-8"));
        assert!(Skin::parse(b"").is_err());
    }

    const WIDGETS: &str = r##"[Variables]
Cor=255,255,255,235

[Cpu]
Measure=CPU
[Ram]
Measure=Memory
Update=5
[Disco]
Measure=Disk
Drive=D:
[Natal]
Measure=Countdown
Date=2026-12-25
[Lisboa]
Measure=Weather
Latitude=38.72
Longitude=-9.14
[Tokyo]
Measure=Time
Format=%H:%M:%S
TimeZone=Tokyo Standard Time

[Fundo]
Meter=Image
X=10
Y=5
W=300
H=(100+20)
SolidColor=0,0,0,1
[Barra]
Meter=Bar
MeasureName=Cpu
X=10
Y=20
W=200
H=6
BarColor=#Cor#
[Rotulo]
Meter=String
Text=CPU
X=0
Y=10
StringAlign=LeftCenter
FontFace=Segoe UI
FontSize=10
FontColor=#Cor#
[Valor]
Meter=String
MeasureName=cpu
Text=%1%
X=300
Y=10
StringAlign=RightCenter
FontFace=Segoe UI
FontSize=10
FontColor=#Cor#
[Mes]
Meter=Calendar
X=5
Y=6
W=30
H=24
FontFace=Segoe UI
FontSize=11
FontColor=#Cor#
TodayColor=#Cor#
TodayFontColor=0,0,0
[Outros]
Meter=Bar
MeasureName=Ram
W=1
H=1
BarColor=1,1,1
[Mais]
Meter=Bar
MeasureName=Disco
W=1
H=1
BarColor=1,1,1
[Dias]
Meter=String
MeasureName=Natal
X=0
Y=0
StringAlign=CenterCenter
FontFace=Segoe UI
FontSize=10
FontColor=1,1,1
[Tempo]
Meter=String
MeasureName=Lisboa
X=0
Y=0
StringAlign=CenterCenter
FontFace=Segoe UI
FontSize=10
FontColor=1,1,1
[Japao]
Meter=String
MeasureName=Tokyo
X=0
Y=0
StringAlign=CenterCenter
FontFace=Segoe UI
FontSize=10
FontColor=1,1,1
"##;

    #[test]
    fn widgets() {
        let skin = parse(WIDGETS);
        assert_eq!((skin.width, skin.height, skin.meters.len()), (310, 125, 10));
        let names: Vec<&str> = skin.measures.iter().map(|m| m.name.as_str()).collect();
        assert_eq!(names, ["cpu", "ram", "disco", "natal", "lisboa", "tokyo"]);
        assert_eq!(skin.measures.iter().map(|m| m.update).collect::<Vec<_>>(), [2, 5, 60, 60, 1800, 60]);
        assert!(matches!(&skin.measures[2].source, Source::Disk(d) if d == "D:"));
        assert!(matches!(skin.measures[3].source, Source::Countdown(d) if d == days_from_civil(2026, 12, 25)));
        let Source::Weather { latitude, longitude, format } = &skin.measures[4].source else { panic!() };
        assert!(near(*latitude, 38.72) && near(*longitude, -9.14) && format == "%I %T°");
        let Source::Time { zone: Some(zone), .. } = &skin.measures[5].source else { panic!() };
        assert_eq!(zone, "Tokyo Standard Time");

        let Meter::Bar { area, color, back, measure: 0 } = &skin.meters[1] else { panic!("bar") };
        assert_eq!((*area, color[3], *back), ([10.0, 20.0, 200.0, 6.0], 235.0 / 255.0, [0.0; 4]));
        let t = texts(&skin);
        assert_eq!((t[0].template.as_str(), t[0].measure, t[0].align), ("CPU", None, Align::Left));
        assert_eq!((t[1].template.as_str(), t[1].measure, t[1].align), ("%1%", Some(0), Align::Right));
        let Meter::Calendar(c) = &skin.meters[4] else { panic!("calendar") };
        assert_eq!((c.x, c.y, c.cell, c.week_start, c.today_text), (5.0, 6.0, (30.0, 24.0), 1, [0.0, 0.0, 0.0, 1.0]));
        assert_eq!(c.days, ["Mo", "Tu", "We", "Th", "Fr", "Sa", "Su"]);
    }

    #[test]
    fn widget_problems_are_named() {
        for (from, to, want) in [
            ("Measure=CPU", "Measure=GPU", "[cpu] Measure: \"GPU\" is not supported"),
            ("Update=5", "Update=0", "[ram] Update: must be at least 1"),
            ("Date=2026-12-25", "Date=2026-02-30", "[natal] Date: \"2026-02-30\" is not a date"),
            ("Date=2026-12-25", "Date=25/12/2026", "is not a date"),
            ("Latitude=38.72", "Latitude=north", "[lisboa] Latitude"),
            ("Longitude=-9.14", "", "[lisboa] Longitude is missing"),
            ("Longitude=-9.14", "Longitude=-9.14\nFormat=%C", "[lisboa] Format: unsupported code"),
            ("BarColor=#Cor#", "", "[barra] BarColor is missing"),
            ("MeasureName=Cpu", "MeasureName=Gpu", "[barra] MeasureName=Gpu: there is no such Measure"),
            ("TodayColor=#Cor#", "TodayColor=#Cor#\nWeekStart=3", "[mes] WeekStart"),
            ("TodayColor=#Cor#", "TodayColor=#Cor#\nDays=S,M,T", "[mes] Days: needs 7"),
            ("StringAlign=RightCenter", "StringAlign=RightBottom", "\"RightBottom\" is not supported"),
        ] {
            assert!(WIDGETS.contains(from), "{from}");
            let e = Skin::parse(WIDGETS.replacen(from, to, 1).as_bytes()).err().unwrap_or_default();
            assert!(e.contains(want), "{from} -> {to}: got {e:?}");
        }
        let sunday = parse(&WIDGETS.replace("TodayColor=#Cor#", "TodayColor=#Cor#\nWeekStart=0\nDays=D,S,T,Q,Q,S,S"));
        let Meter::Calendar(c) = &sunday.meters[4] else { panic!("calendar") };
        assert_eq!((c.week_start, c.days.join("")), (0, "DSTQQSS".to_string()));
    }

    #[test]
    fn weather_texts() {
        assert_eq!(weather_text("%I %T°", None).unwrap(), "– –°");
        assert_eq!(weather_text("%I %T°", Some((12.6, 0, true))).unwrap(), "☀ 13°");
        assert_eq!(weather_text("%T° %I", Some((-0.4, 0, false))).unwrap(), "0° ☾");
        assert_eq!(weather_text("%T", Some((-7.5, 3, true))).unwrap(), "-8");
        assert_eq!(weather_text("%I", Some((1.0, 73, true))).unwrap(), "❄");
        assert_eq!(weather_text("%I", Some((1.0, 61, true))).unwrap(), "🌧");
        for bad in ["%", "%t", "%é"] {
            assert!(weather_text(bad, None).is_err(), "{bad}");
        }
    }

    #[test]
    fn dates() {
        assert_eq!(days_from_civil(1970, 1, 1), 0);
        assert_eq!(days_from_civil(2000, 3, 1), 11_017);
        assert_eq!(days_from_civil(2027, 1, 1) - days_from_civil(2026, 12, 10), 22);
        assert_eq!([1, 2, 4, 12].map(|m| days_in_month(2026, m)), [31, 28, 30, 31]);
        assert_eq!((days_in_month(2024, 2), days_in_month(2000, 2), days_in_month(1900, 2)), (29, 29, 28));
        assert_eq!(parse_date("2028-02-29"), Ok(days_from_civil(2028, 2, 29)));
        for bad in ["2027-02-29", "2027-13-01", "2027-00-10", "2027-1", "", "a-b-c"] {
            assert!(parse_date(bad).is_err(), "{bad}");
        }
    }
}
