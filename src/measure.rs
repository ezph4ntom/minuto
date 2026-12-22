//! Turns measures into what the meters show, and fetches the weather in the background.

use crate::skin::{self, Meter, Skin, Source};
use std::sync::mpsc::{Receiver, Sender, channel};
use windows::Win32::Foundation::{FILETIME, LPARAM, SYSTEMTIME, WPARAM};
use windows::Win32::Networking::WinHttp::*;
use windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
use windows::Win32::System::SystemInformation::{GetLocalTime, GetSystemTime, GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows::Win32::System::Threading::GetSystemTimes;
use windows::Win32::System::Time::*;
use windows::Win32::UI::WindowsAndMessaging::{PostThreadMessageW, WM_APP};
use windows::core::{HSTRING, PCWSTR, w};

pub const SECOND: i64 = 10_000_000; // in FILETIME units

/// What one meter shows. A widget is drawn again only when this changes.
#[derive(Clone, PartialEq, Debug)]
pub enum Shown {
    Nothing,
    Text(String),
    Fill(f32), // 0..=1, in steps of 1%
    Month { year: i64, month: i64, today: i64, weekday: i64 },
}

/// The state of one widget's measures.
pub struct Live {
    states: Vec<State>,
}

enum State {
    Time(Option<Box<DYNAMIC_TIME_ZONE_INFORMATION>>),
    Sampled { value: f64, due: i64, cpu: (u64, u64) },
    Countdown,
    Weather(usize), // in Forecasts
}

impl Live {
    pub fn new(skin: &Skin, forecasts: &mut Forecasts) -> Result<Live, String> {
        let state = |m: &skin::Measure| match &m.source {
            Source::Time { zone: Some(zone), .. } => match find_zone(zone) {
                Some(z) => Ok(State::Time(Some(Box::new(z)))),
                None => Err(format!("[{}] TimeZone: \"{zone}\" is not a Windows time zone, like Tokyo Standard Time", m.name)),
            },
            Source::Time { zone: None, .. } => Ok(State::Time(None)),
            Source::Cpu | Source::Memory | Source::Disk(_) => Ok(State::Sampled { value: 0.0, due: 0, cpu: (0, 0) }),
            Source::Countdown(_) => Ok(State::Countdown),
            Source::Weather { latitude, longitude, .. } => Ok(State::Weather(forecasts.add((*latitude, *longitude), m.update))),
        };
        Ok(Live { states: skin.measures.iter().map(state).collect::<Result<_, _>>()? })
    }

    /// Samples what is due, then says what each meter shows.
    pub fn shown(&mut self, skin: &Skin, now: i64, forecasts: &Forecasts) -> Vec<Shown> {
        for (state, m) in self.states.iter_mut().zip(&skin.measures) {
            if let State::Sampled { value, due, cpu } = state
                && now >= *due
            {
                *value = sample(&m.source, cpu);
                *due = next_multiple(now, m.update as i64 * SECOND);
            }
        }
        let local = unsafe { GetLocalTime() };
        let today = skin::days_from_civil(local.wYear as i64, local.wMonth as i64, local.wDay as i64);
        // A number, for bars, and a text.
        let value = |i: usize| -> (f64, String) {
            match (&self.states[i], &skin.measures[i].source) {
                (State::Time(zone), Source::Time { format, .. }) => {
                    let t = zone.as_ref().map_or(local, |z| zone_time(z).unwrap_or(local));
                    (0.0, skin::format_time(format, &t).unwrap_or_default())
                }
                (State::Sampled { value, .. }, _) => (*value, format!("{value:.0}")),
                (State::Countdown, Source::Countdown(date)) => {
                    let days = (date - today).max(0);
                    (days as f64, days.to_string())
                }
                (State::Weather(f), Source::Weather { format, .. }) => {
                    let now = forecasts.list[*f].now;
                    (now.map_or(0.0, |n| n.0), skin::weather_text(format, now).unwrap_or_default())
                }
                _ => (0.0, String::new()),
            }
        };
        let show = |meter: &Meter| match meter {
            Meter::Image { .. } => Shown::Nothing,
            Meter::Text(t) => Shown::Text(match t.measure {
                Some(i) => t.template.replace("%1", &value(i).1),
                None => t.template.clone(),
            }),
            Meter::Bar { measure, .. } => Shown::Fill(value(*measure).0.clamp(0.0, 100.0).round() as f32 / 100.0),
            Meter::Calendar(_) => Shown::Month {
                year: local.wYear as i64,
                month: local.wMonth as i64,
                today: local.wDay as i64,
                weekday: local.wDayOfWeek as i64,
            },
        };
        skin.meters.iter().map(show).collect()
    }

    /// When what this widget shows may change next. Every minute at least, for the date.
    pub fn next_change(&self, skin: &Skin, now: i64) -> i64 {
        let mut next = next_multiple(now, 60 * SECOND);
        for (state, m) in self.states.iter().zip(&skin.measures) {
            match (state, &m.source) {
                (State::Time(_), Source::Time { format, .. }) if format.contains("%S") => {
                    next = next.min(next_multiple(now, SECOND));
                }
                (State::Sampled { due, .. }, _) => next = next.min(*due),
                _ => {}
            }
        }
        next
    }
}

/// The next whole multiple of `step` after `now`. Whole UTC minutes start with whole local ones.
pub fn next_multiple(now: i64, step: i64) -> i64 {
    (now / step + 1) * step
}

fn ticks(t: FILETIME) -> u64 {
    ((t.dwHighDateTime as u64) << 32) | t.dwLowDateTime as u64
}

/// A percentage. The processor's is the busy share since the last sample, or since the start of Windows.
fn sample(source: &Source, cpu: &mut (u64, u64)) -> f64 {
    unsafe {
        match source {
            Source::Cpu => {
                let (mut idle, mut kernel, mut user) = Default::default();
                if GetSystemTimes(Some(&mut idle), Some(&mut kernel), Some(&mut user)).is_err() {
                    return 0.0;
                }
                let (idle, total) = (ticks(idle), ticks(kernel) + ticks(user)); // kernel time includes idle
                let (was_idle, was_total) = std::mem::replace(cpu, (idle, total));
                let (idle, total) = (idle.saturating_sub(was_idle), total.saturating_sub(was_total));
                if total == 0 { 0.0 } else { 100.0 * (1.0 - idle as f64 / total as f64) }
            }
            Source::Memory => {
                let mut status = MEMORYSTATUSEX { dwLength: size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
                GlobalMemoryStatusEx(&mut status).map_or(0.0, |()| status.dwMemoryLoad as f64)
            }
            Source::Disk(drive) => {
                let path = HSTRING::from(format!(r"{}\", drive.trim_end_matches('\\')));
                let (mut total, mut free) = (0u64, 0u64);
                match GetDiskFreeSpaceExW(&path, None, Some(&mut total), Some(&mut free)) {
                    Ok(()) if total > 0 => 100.0 * (1.0 - free as f64 / total as f64),
                    _ => 0.0,
                }
            }
            _ => 0.0,
        }
    }
}

fn find_zone(name: &str) -> Option<DYNAMIC_TIME_ZONE_INFORMATION> {
    (0..).map_while(|i| unsafe {
        let mut zone = DYNAMIC_TIME_ZONE_INFORMATION::default();
        (EnumDynamicTimeZoneInformation(i, &mut zone) == 0).then_some(zone)
    })
    .find(|z| {
        let key = &z.TimeZoneKeyName;
        let key = String::from_utf16_lossy(&key[..key.iter().position(|c| *c == 0).unwrap_or(key.len())]);
        key.eq_ignore_ascii_case(name.trim())
    })
}

fn zone_time(zone: &DYNAMIC_TIME_ZONE_INFORMATION) -> Option<SYSTEMTIME> {
    let mut t = SYSTEMTIME::default();
    unsafe { SystemTimeToTzSpecificLocalTimeEx(Some(zone), &GetSystemTime(), &mut t) }.ok().map(|()| t)
}

/// The current weather of each place the widgets ask for, fetched on another thread.
pub struct Forecasts {
    list: Vec<Forecast>,
    sender: Sender<(usize, Option<Weather>)>,
    results: Receiver<(usize, Option<Weather>)>,
}

type Weather = (f64, i32, bool); // temperature, WMO code, daytime

struct Forecast {
    place: (f32, f32),
    every: i64,
    now: Option<Weather>,
    due: i64,
    busy: bool,
    used: bool, // by a widget that is on
}

impl Forecasts {
    pub fn new() -> Forecasts {
        let (sender, results) = channel();
        Forecasts { list: Vec::new(), sender, results }
    }

    fn add(&mut self, place: (f32, f32), seconds: u32) -> usize {
        let every = seconds as i64 * SECOND;
        if let Some(i) = self.list.iter().position(|f| f.place == place) {
            self.list[i].every = self.list[i].every.min(every);
            return i;
        }
        self.list.push(Forecast { place, every, now: None, due: 0, busy: false, used: true });
        self.list.len() - 1
    }

    /// Takes in finished fetches and starts the ones that are due. Each fetch wakes `thread` when it ends.
    pub fn update<'a>(&mut self, now: i64, thread: u32, widgets: impl Iterator<Item = &'a Live>) {
        let used: Vec<usize> = (widgets.flat_map(|w| &w.states))
            .filter_map(|s| if let State::Weather(i) = s { Some(*i) } else { None })
            .collect();
        for (i, f) in self.list.iter_mut().enumerate() {
            f.used = used.contains(&i);
        }
        while let Ok((i, weather)) = self.results.try_recv() {
            let f = &mut self.list[i];
            f.busy = false;
            match weather {
                Some(w) => (f.now, f.due) = (Some(w), now + f.every),
                None => f.due = now + 60 * SECOND, // offline, or just woken from sleep
            }
        }
        for (i, f) in self.list.iter_mut().enumerate().filter(|(_, f)| f.used && !f.busy && now >= f.due) {
            f.busy = true;
            let (sender, place) = (self.sender.clone(), f.place);
            std::thread::spawn(move || {
                let _ = sender.send((i, fetch(place)));
                let _ = unsafe { PostThreadMessageW(thread, WM_APP, WPARAM(0), LPARAM(0)) };
            });
        }
    }

    pub fn next_fetch(&self) -> i64 {
        self.list.iter().filter(|f| f.used && !f.busy).map(|f| f.due).min().unwrap_or(i64::MAX)
    }
}

/// From Open-Meteo, which needs no account or key.
fn fetch((latitude, longitude): (f32, f32)) -> Option<Weather> {
    let path = format!("/v1/forecast?latitude={latitude}&longitude={longitude}&current=temperature_2m,weather_code,is_day");
    parse_current(&unsafe { get("api.open-meteo.com", &path) }?)
}

pub fn parse_current(json: &str) -> Option<Weather> {
    let current = &json[json.find("\"current\":")?..];
    let field = |key: &str| -> Option<f64> {
        let key = format!("\"{key}\":");
        let rest = current[current.find(&key)? + key.len()..].trim_start();
        let end = rest.find(|c: char| !(c.is_ascii_digit() || "+-.eE".contains(c))).unwrap_or(rest.len());
        rest[..end].parse().ok()
    };
    Some((field("temperature_2m")?, field("weather_code")? as i32, field("is_day")? != 0.0))
}

struct Handle(*mut core::ffi::c_void);

impl Drop for Handle {
    fn drop(&mut self) {
        let _ = unsafe { WinHttpCloseHandle(self.0) };
    }
}

fn open(handle: *mut core::ffi::c_void) -> Option<Handle> {
    (!handle.is_null()).then_some(Handle(handle))
}

unsafe fn get(host: &str, path: &str) -> Option<String> {
    unsafe {
        let none = PCWSTR::null();
        let session = open(WinHttpOpen(w!("Minuto"), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, none, none, 0))?;
        WinHttpSetTimeouts(session.0, 10_000, 10_000, 10_000, 10_000).ok()?;
        let connection = open(WinHttpConnect(session.0, &HSTRING::from(host), 443, 0))?;
        let path = HSTRING::from(path);
        let request = open(WinHttpOpenRequest(connection.0, w!("GET"), &path, none, none, std::ptr::null(), WINHTTP_FLAG_SECURE))?;
        WinHttpSendRequest(request.0, None, None, 0, 0, 0).ok()?;
        WinHttpReceiveResponse(request.0, std::ptr::null_mut()).ok()?;
        let (mut status, mut size) = (0u32, 4u32);
        let flags = WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER;
        WinHttpQueryHeaders(request.0, flags, none, Some(&mut status as *mut u32 as _), &mut size, std::ptr::null_mut()).ok()?;
        if status != 200 {
            return None;
        }
        let (mut body, mut buffer) = (Vec::new(), [0u8; 4096]);
        loop {
            let mut read = 0;
            WinHttpReadData(request.0, buffer.as_mut_ptr() as _, buffer.len() as u32, &mut read).ok()?;
            if read == 0 || body.len() > 1 << 20 {
                break;
            }
            body.extend_from_slice(&buffer[..read as usize]);
        }
        String::from_utf8(body).ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn open_meteo_answer() {
        let json = r#"{"latitude":38.72,"current_units":{"time":"iso8601","temperature_2m":"°C","weather_code":"wmo code","is_day":""},"current":{"time":"2026-12-10T14:00","interval":900,"temperature_2m":-3.5,"weather_code":61,"is_day":0}}"#;
        assert_eq!(parse_current(json), Some((-3.5, 61, false)));
        assert_eq!(parse_current(&json.replace(":-3.5,", ": 14,")), Some((14.0, 61, false)));
        assert_eq!(parse_current(r#"{"error":true,"reason":"Latitude must be in range"}"#), None);
        assert_eq!(parse_current(&json.replace("\"is_day\":0", "")), None);
    }

    #[test]
    fn steps() {
        assert_eq!(next_multiple(0, 60), 60);
        assert_eq!(next_multiple(59, 60), 60);
        assert_eq!(next_multiple(60, 60), 120);
    }

    #[test]
    fn time_zones() {
        assert!(find_zone("Tokyo Standard Time").is_some() && find_zone("tokyo standard time ").is_some());
        assert!(find_zone("Atlantis Time").is_none());
        let tokyo = zone_time(&find_zone("Tokyo Standard Time").unwrap()).unwrap();
        let utc = unsafe { GetSystemTime() };
        assert_eq!((tokyo.wHour + 24 - utc.wHour) % 24, 9);
    }

    #[test]
    fn samples() {
        let mut cpu = (0, 0);
        for source in [Source::Cpu, Source::Memory, Source::Disk("C:".into())] {
            let v = sample(&source, &mut cpu);
            assert!(v > 0.0 && v < 100.0, "{v}");
        }
        std::thread::sleep(std::time::Duration::from_millis(300));
        let v = sample(&Source::Cpu, &mut cpu);
        assert!((0.0..=100.0).contains(&v), "{v}");
        assert_eq!(sample(&Source::Disk("Q:".into()), &mut cpu), 0.0);
    }
}
