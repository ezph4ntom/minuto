//! Reads the skin files that describe the clock.

use windows::Win32::Foundation::SYSTEMTIME;

pub type Color = [f32; 4]; // straight RGBA, 0..=1

pub enum Meter {
    Image { w: f32, h: f32, color: Color },
    Text(Text),
}

pub struct Text {
    pub format: String,
    pub x: f32,
    pub y: f32,
    pub font: String,
    pub weight: i32,
    pub size: f32, // points
    pub color: Color,
    pub antialias: bool,
    pub matrix: [f32; 6],
}

pub struct Skin {
    pub width: i32,
    pub height: i32,
    pub meters: Vec<Meter>,
}

type Pairs = Vec<(String, String)>; // lower-cased key, raw value

impl Skin {
    pub fn parse(bytes: &[u8]) -> Result<Skin, String> {
        let sections = read_sections(bytes)?;
        let mut vars = Pairs::new();
        for (key, value) in sections.iter().filter(|s| s.0 == "variables").flat_map(|s| &s.1) {
            let value = expand(value, &vars);
            vars.push((key.clone(), value));
        }

        let mut skin = Skin { width: 0, height: 0, meters: Vec::new() };
        for (name, pairs) in &sections {
            let get = |key: &str| lookup(pairs, key).map(|v| expand(v, &vars));
            let need = |key: &str| get(key).ok_or(format!("[{name}] {key} is missing"));
            let at = |key: &str, e: String| format!("[{name}] {key}: {e}");
            let num = |key: &str| number(&need(key)?).map_err(|e| at(key, e));
            let color = |key: &str| parse_color(&need(key)?).map_err(|e| at(key, e));

            match get("Meter").unwrap_or_default().to_lowercase().as_str() {
                "image" => {
                    let (w, h) = (num("W")?, num("H")?);
                    skin.width = skin.width.max(w.ceil() as i32);
                    skin.height = skin.height.max(h.ceil() as i32);
                    skin.meters.push(Meter::Image { w, h, color: color("SolidColor")? });
                }
                "string" => {
                    let align = need("StringAlign")?;
                    if !align.eq_ignore_ascii_case("CenterCenter") {
                        return Err(at("StringAlign", format!("\"{align}\" is not supported")));
                    }
                    skin.meters.push(Meter::Text(Text {
                        format: time_format(&sections, &need("MeasureName")?, &vars)?,
                        x: num("X")?,
                        y: num("Y")?,
                        font: need("FontFace")?,
                        weight: if get("FontWeight").is_some() { num("FontWeight")? as i32 } else { 400 },
                        size: num("FontSize")?,
                        color: color("FontColor")?,
                        antialias: get("AntiAlias").is_some() && num("AntiAlias")? != 0.0,
                        matrix: match get("TransformationMatrix") {
                            Some(m) => parse_matrix(&m).map_err(|e| at("TransformationMatrix", e))?,
                            None => [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
                        },
                    }));
                }
                _ => {}
            }
        }
        if !(1..=8192).contains(&skin.width) || !(1..=8192).contains(&skin.height) {
            return Err("no Meter=Image with W and H between 1 and 8192".into());
        }
        Ok(skin)
    }
}

fn read_sections(bytes: &[u8]) -> Result<Vec<(String, Pairs)>, String> {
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

fn lookup<'a>(pairs: &'a Pairs, key: &str) -> Option<&'a str> {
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

fn time_format(sections: &[(String, Pairs)], name: &str, vars: &Pairs) -> Result<String, String> {
    let (_, pairs) = sections
        .iter()
        .find(|(n, p)| *n == name.to_lowercase() && lookup(p, "Measure").is_some_and(|m| m.eq_ignore_ascii_case("Time")))
        .ok_or(format!("MeasureName={name}: there is no such Measure=Time"))?;
    let format = expand(lookup(pairs, "Format").ok_or(format!("[{name}] Format is missing"))?, vars);
    let any_day = SYSTEMTIME { wMonth: 1, ..Default::default() };
    format_time(&format, &any_day).map_err(|e| format!("[{name}] Format: {e}"))?;
    Ok(format)
}

/// Supports the codes the skins use. All of them change at most once a minute.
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
            [b'A', ..] => (DAYS[t.wDayOfWeek as usize].into(), 1),
            [b'B', ..] => (MONTHS[t.wMonth as usize - 1].into(), 1),
            [b'#', b'd', ..] => (t.wDay.to_string(), 2),
            _ => return Err(format!("unsupported code in \"{format}\" (known: %H %M %A %B %#d)")),
        };
        out.push_str(&text);
        rest = &code[length..];
    }
    Ok(out + rest)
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
        let Meter::Image { w, h, color } = &skin.meters[0] else { panic!("background is not first") };
        assert_eq!((*w, *h), (600.0, 215.0));
        assert_eq!(*color, [0.0, 0.0, 0.0, 1.0 / 255.0]);

        let t = texts(skin);
        assert_eq!((t[0].format.as_str(), t[1].format.as_str()), ("%H:%M", "%A, %#d %B"));
        assert_eq!((t[0].x, t[0].y, t[1].x, t[1].y), (300.0, 82.0, 300.0, 182.0));
        assert_eq!((t[0].font.as_str(), t[0].weight, t[0].size), ("Segoe UI", 700, 120.0));
        assert_eq!((t[1].font.as_str(), t[1].weight, t[1].size), ("Segoe UI", 400, 20.0));
        assert_eq!(t[0].color, [20.0 / 255.0, 28.0 / 255.0, 36.0 / 255.0, 225.0 / 255.0]);
        assert!(t[0].antialias && t[1].antialias);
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
        let example = concat!(env!("CARGO_MANIFEST_DIR"), r"\example\Relogio");
        for folder in [example, &crate::skins_folder()] {
            for name in ["Claro.ini", "Escuro.ini"] {
                let path = format!(r"{folder}\{name}");
                // The example must be there. The other folder only exists once it is installed.
                if folder != example && !std::fs::exists(folder).unwrap() {
                    continue;
                }
                let skin = Skin::parse(&std::fs::read(&path).unwrap()).unwrap_or_else(|e| panic!("{path}: {e}"));
                assert_eq!(texts(&skin).len(), 2, "{path}");
            }
        }
    }

    #[test]
    fn variant_colors() {
        let claro = ESCURO.replace("Cor=20,28,36,225", "Cor=255,255,255,235");
        assert_eq!(texts(&parse(&claro))[0].color, [1.0, 1.0, 1.0, 235.0 / 255.0]);
    }

    #[test]
    fn escala_changes_the_stretch() {
        let skin = parse(&ESCURO.replace("\nEscalaX=1.15", "\nEscalaX=1.3"));
        let m = texts(&skin)[0].matrix;
        assert!(near(m[0], 1.3) && near(m[4], -90.0), "{m:?}");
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
        for bad in ["%S", "%", "%#", "%#é", "%é"] {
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
            ("MeasureName=MedidaHora", "MeasureName=Nada", "MeasureName=Nada"),
            ("Format=%H:%M", "Format=%H:%M:%S", "unsupported code"),
            ("(300*(1-#EscalaX#))", "(300*", "[hora] TransformationMatrix"),
            ("#EscalaX#;0;0;", "#EscalaX#;0;", "does not have 6 values"),
            ("[Fundo]", "[Fundo", "line 27: section"),
            ("Meter=Image", "Meter=Nada", "no Meter=Image"),
            ("StringAlign=CenterCenter", "StringAlign=Left", "StringAlign"),
        ] {
            assert!(ESCURO.contains(from), "{from}");
            let e = Skin::parse(ESCURO.replacen(from, to, 1).as_bytes()).err().unwrap_or_default();
            assert!(e.contains(want), "{from} -> {to}: got {e:?}");
        }
        assert!(Skin::parse(&[0xff, 0xfe, b'[', 0]).err().unwrap().contains("UTF-8"));
        assert!(Skin::parse(b"").is_err());
    }
}
