//! Native Win32 `WinHttp` Weather Provider (Open-Meteo, zero external HTTP crates).
//!
//! Privacy & efficiency guarantees:
//! - Strictly opt-in: never makes a network call unless explicitly requested (`search_cities`
//!   or `fetch_forecast` with valid coordinates and expired cache / manual refresh).
//! - Uses `windows_core::link!("winhttp.dll" ...)` with `WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY`,
//!   TLS HTTPS, 6-second timeout, and a hard 256 KiB response size cap.
//! - Persists the latest forecast to `<cache_dir>/weather.json` so offline launches or
//!   rate-limited intervals serve cached data cleanly.

use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use rwe_core::WeatherCityMatch;
use serde::{Deserialize, Serialize};
use tracing::debug;

const WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY: u32 = 4;
const WINHTTP_FLAG_SECURE: u32 = 0x0080_0000;
const INTERNET_DEFAULT_HTTPS_PORT: u16 = 443;
const WINHTTP_QUERY_STATUS_CODE: u32 = 19;
const WINHTTP_QUERY_FLAG_NUMBER: u32 = 0x2000_0000;
const MAX_RESPONSE_BYTES: usize = 256 * 1024;
const REQUEST_TIMEOUT_MS: i32 = 6_000;

type HInternet = *mut c_void;

windows_core::link!("winhttp.dll" "system" fn WinHttpOpen(
    pszagentw: *const u16,
    dwaccesstype: u32,
    pszproxyw: *const u16,
    pszproxybypassw: *const u16,
    dwflags: u32
) -> HInternet);

windows_core::link!("winhttp.dll" "system" fn WinHttpSetTimeouts(
    hinternet: HInternet,
    nresolvetimeout: i32,
    nconnecttimeout: i32,
    nsendtimeout: i32,
    nreceivetimeout: i32
) -> i32);

windows_core::link!("winhttp.dll" "system" fn WinHttpConnect(
    hsession: HInternet,
    pswzservername: *const u16,
    nserverport: u16,
    dwreserved: u32
) -> HInternet);

windows_core::link!("winhttp.dll" "system" fn WinHttpOpenRequest(
    hconnect: HInternet,
    pwszverb: *const u16,
    pwszobjectname: *const u16,
    pwszversion: *const u16,
    pwszreferrer: *const u16,
    ppwszaccepttypes: *const *const u16,
    dwflags: u32
) -> HInternet);

windows_core::link!("winhttp.dll" "system" fn WinHttpSendRequest(
    hrequest: HInternet,
    lpszheaders: *const u16,
    dwheaderslength: u32,
    lpoptional: *mut c_void,
    dwoptionallength: u32,
    dwtotallength: u32,
    dwcontext: usize
) -> i32);

windows_core::link!("winhttp.dll" "system" fn WinHttpReceiveResponse(
    hrequest: HInternet,
    lpreserved: *mut c_void
) -> i32);

windows_core::link!("winhttp.dll" "system" fn WinHttpQueryHeaders(
    hrequest: HInternet,
    dwinfolevel: u32,
    pwszname: *const u16,
    lpbuffer: *mut c_void,
    lpdwbufferlength: *mut u32,
    lpdwindex: *mut u32
) -> i32);

windows_core::link!("winhttp.dll" "system" fn WinHttpQueryDataAvailable(
    hrequest: HInternet,
    lpdwnumberofbytesavailable: *mut u32
) -> i32);

windows_core::link!("winhttp.dll" "system" fn WinHttpReadData(
    hrequest: HInternet,
    lpbuffer: *mut c_void,
    dwnumberofbytestoread: u32,
    lpdwnumberofbytesread: *mut u32
) -> i32);

windows_core::link!("winhttp.dll" "system" fn WinHttpCloseHandle(hinternet: HInternet) -> i32);

struct WinHttpGuard(HInternet);

impl Drop for WinHttpGuard {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                WinHttpCloseHandle(self.0);
            }
        }
    }
}

fn to_wide_null(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Weather icon category mapped from WMO weather interpretation codes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WeatherIconKind {
    #[default]
    ClearDay,
    ClearNight,
    PartlyCloudy,
    Cloudy,
    Fog,
    Drizzle,
    Rain,
    Snow,
    Thunderstorm,
}

/// Single hourly forecast entry (next 4 hours).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HourlyForecastPoint {
    pub hour_label: String,
    pub temp_c: f32,
    pub weather_code: u16,
    pub icon: WeatherIconKind,
}

/// Cached or freshly fetched Open-Meteo weather snapshot.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WeatherSnapshot {
    pub city_name: String,
    pub temp_c: f32,
    pub apparent_c: f32,
    pub humidity_pct: u8,
    pub wind_kmh: f32,
    pub weather_code: u16,
    pub is_day: bool,
    pub condition_label: String,
    pub icon: WeatherIconKind,
    pub hourly: Vec<HourlyForecastPoint>,
    pub fetched_unix_secs: i64,
    #[serde(default)]
    pub is_cached: bool,
}

/// Converts Celsius to Fahrenheit.
#[inline]
pub fn celsius_to_fahrenheit(c: f32) -> f32 {
    c * 9.0 / 5.0 + 32.0
}

/// RFC 3986 percent-encoding for URL query parameter values.
pub fn percent_encode_query(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for byte in s.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(byte as char);
            }
            b' ' => out.push_str("%20"),
            other => {
                use std::fmt::Write;
                let _ = write!(&mut out, "%{other:02X}");
            }
        }
    }
    out
}

/// Maps WMO weather interpretation code (0..=99) + day/night flag to a concise label & icon.
pub fn map_wmo_weather_code(code: u16, is_day: bool) -> (&'static str, WeatherIconKind) {
    match code {
        0 => (
            if is_day { "Clear" } else { "Clear Night" },
            if is_day {
                WeatherIconKind::ClearDay
            } else {
                WeatherIconKind::ClearNight
            },
        ),
        1 => ("Mostly Clear", WeatherIconKind::PartlyCloudy),
        2 => ("Partly Cloudy", WeatherIconKind::PartlyCloudy),
        3 => ("Overcast", WeatherIconKind::Cloudy),
        45 | 48 => ("Fog", WeatherIconKind::Fog),
        51 | 53 | 55 | 56 | 57 => ("Drizzle", WeatherIconKind::Drizzle),
        61 | 63 | 65 | 66 | 67 | 80 | 81 | 82 => ("Rain", WeatherIconKind::Rain),
        71 | 73 | 75 | 77 | 85 | 86 => ("Snow", WeatherIconKind::Snow),
        95 | 96 | 99 => ("Thunderstorm", WeatherIconKind::Thunderstorm),
        _ => ("Cloudy", WeatherIconKind::Cloudy),
    }
}

#[derive(Deserialize)]
struct OpenMeteoGeoResponse {
    #[serde(default)]
    results: Vec<OpenMeteoGeoItem>,
}

#[derive(Deserialize)]
struct OpenMeteoGeoItem {
    name: String,
    #[serde(default)]
    admin1: Option<String>,
    #[serde(default)]
    country: Option<String>,
    latitude: f64,
    longitude: f64,
}

/// Parses Open-Meteo Geocoding API JSON into a list of [`WeatherCityMatch`] entries.
pub fn parse_open_meteo_geocoding_json(json: &str) -> Result<Vec<WeatherCityMatch>, String> {
    let parsed: OpenMeteoGeoResponse =
        serde_json::from_str(json).map_err(|e| format!("geocoding json parse error: {e}"))?;
    Ok(parsed
        .results
        .into_iter()
        .map(|r| WeatherCityMatch {
            name: r.name,
            admin1: r.admin1,
            country: r.country,
            latitude: r.latitude,
            longitude: r.longitude,
        })
        .collect())
}

#[derive(Deserialize)]
struct OpenMeteoForecastResponse {
    current: OpenMeteoCurrent,
    #[serde(default)]
    hourly: Option<OpenMeteoHourly>,
}

#[derive(Deserialize)]
struct OpenMeteoCurrent {
    #[serde(default)]
    time: String,
    temperature_2m: f32,
    #[serde(default)]
    apparent_temperature: Option<f32>,
    #[serde(default)]
    relative_humidity_2m: Option<f32>,
    #[serde(default)]
    wind_speed_10m: Option<f32>,
    #[serde(default)]
    weather_code: u16,
    #[serde(default)]
    is_day: u8,
}

#[derive(Deserialize)]
struct OpenMeteoHourly {
    #[serde(default)]
    time: Vec<String>,
    #[serde(default)]
    temperature_2m: Vec<f32>,
    #[serde(default)]
    weather_code: Vec<u16>,
}

/// Parses Open-Meteo Forecast API JSON into a [`WeatherSnapshot`] with up to 4 upcoming hours.
pub fn parse_open_meteo_forecast_json(
    json: &str,
    city_name: &str,
) -> Result<WeatherSnapshot, String> {
    let parsed: OpenMeteoForecastResponse =
        serde_json::from_str(json).map_err(|e| format!("forecast json parse error: {e}"))?;

    let is_day = parsed.current.is_day != 0;
    let (label, icon) = map_wmo_weather_code(parsed.current.weather_code, is_day);
    let current_hour_prefix = extract_iso_hour_prefix(&parsed.current.time);

    let mut hourly_points = Vec::new();
    if let Some(hourly) = parsed.hourly {
        let len = hourly
            .time
            .len()
            .min(hourly.temperature_2m.len())
            .min(hourly.weather_code.len());

        // Start from the first hour strictly after `current.time` (or index 0 if unavailable).
        let start_idx = if let Some(prefix) = current_hour_prefix.as_deref() {
            hourly
                .time
                .iter()
                .position(|t| t.as_str() > prefix)
                .unwrap_or(0)
        } else {
            0
        };

        for idx in start_idx..len {
            if hourly_points.len() >= 4 {
                break;
            }
            let raw_t = &hourly.time[idx];
            let hour_label = extract_hhmm(raw_t);
            let hour_num = hour_label
                .get(0..2)
                .and_then(|h| h.parse::<u8>().ok())
                .unwrap_or(12);
            let h_is_day = (6..19).contains(&hour_num);
            let h_code = hourly.weather_code[idx];
            let (_, h_icon) = map_wmo_weather_code(h_code, h_is_day);
            hourly_points.push(HourlyForecastPoint {
                hour_label,
                temp_c: hourly.temperature_2m[idx],
                weather_code: h_code,
                icon: h_icon,
            });
        }
    }

    let now_unix = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);

    Ok(WeatherSnapshot {
        city_name: city_name.to_string(),
        temp_c: parsed.current.temperature_2m,
        apparent_c: parsed
            .current
            .apparent_temperature
            .unwrap_or(parsed.current.temperature_2m),
        humidity_pct: parsed
            .current
            .relative_humidity_2m
            .unwrap_or(0.0)
            .clamp(0.0, 100.0)
            .round() as u8,
        wind_kmh: parsed.current.wind_speed_10m.unwrap_or(0.0).max(0.0),
        weather_code: parsed.current.weather_code,
        is_day,
        condition_label: label.to_string(),
        icon,
        hourly: hourly_points,
        fetched_unix_secs: now_unix,
        is_cached: false,
    })
}

fn extract_iso_hour_prefix(iso: &str) -> Option<String> {
    // e.g. "2026-12-12T15:30" -> "2026-12-12T15:00"
    let t_pos = iso.find('T')?;
    let date_part = &iso[..=t_pos];
    let hour_part = iso.get(t_pos + 1..t_pos + 3)?;
    Some(format!("{date_part}{hour_part}:00"))
}

fn extract_hhmm(iso: &str) -> String {
    if let Some(t_pos) = iso.find('T')
        && let Some(hm) = iso.get(t_pos + 1..t_pos + 6)
    {
        return hm.to_string();
    }
    iso.to_string()
}

/// Performs a native Win32 WinHTTP HTTPS GET request with TLS, automatic proxy detection,
/// 6-second timeout, and a hard 256 KiB response guard.
pub fn winhttp_https_get(host: &str, path_and_query: &str) -> Result<String, String> {
    let user_agent = format!("SoraAura/{}", rwe_core::APP_VERSION);
    winhttp_https_get_with_headers(host, path_and_query, &user_agent, None)
}

/// Performs a native Win32 WinHTTP HTTPS GET request with TLS, automatic proxy detection,
/// custom `User-Agent`, optional CRLF-separated request headers, 6-second timeout,
/// and a hard 256 KiB response guard.
pub fn winhttp_https_get_with_headers(
    host: &str,
    path_and_query: &str,
    user_agent: &str,
    extra_headers: Option<&str>,
) -> Result<String, String> {
    let agent_w = to_wide_null(user_agent);
    let host_w = to_wide_null(host);
    let verb_w = to_wide_null("GET");
    let path_w = to_wide_null(path_and_query);
    let headers_w = extra_headers.filter(|h| !h.is_empty()).map(to_wide_null);

    let session = WinHttpGuard(unsafe {
        WinHttpOpen(
            agent_w.as_ptr(),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            std::ptr::null(),
            std::ptr::null(),
            0,
        )
    });
    if session.0.is_null() {
        return Err("WinHttpOpen failed".to_string());
    }

    unsafe {
        WinHttpSetTimeouts(
            session.0,
            REQUEST_TIMEOUT_MS,
            REQUEST_TIMEOUT_MS,
            REQUEST_TIMEOUT_MS,
            REQUEST_TIMEOUT_MS,
        );
    }

    let connect = WinHttpGuard(unsafe {
        WinHttpConnect(session.0, host_w.as_ptr(), INTERNET_DEFAULT_HTTPS_PORT, 0)
    });
    if connect.0.is_null() {
        return Err(format!("WinHttpConnect failed for {host}"));
    }

    let request = WinHttpGuard(unsafe {
        WinHttpOpenRequest(
            connect.0,
            verb_w.as_ptr(),
            path_w.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            std::ptr::null(),
            WINHTTP_FLAG_SECURE,
        )
    });
    if request.0.is_null() {
        return Err("WinHttpOpenRequest failed".to_string());
    }

    let (headers_ptr, headers_len) = match &headers_w {
        Some(w) => (w.as_ptr(), w.len().saturating_sub(1) as u32),
        None => (std::ptr::null(), 0),
    };

    let sent = unsafe {
        WinHttpSendRequest(
            request.0,
            headers_ptr,
            headers_len,
            std::ptr::null_mut(),
            0,
            0,
            0,
        )
    };
    if sent == 0 {
        return Err("WinHttpSendRequest failed (network unavailable or timed out)".to_string());
    }

    if unsafe { WinHttpReceiveResponse(request.0, std::ptr::null_mut()) } == 0 {
        return Err("WinHttpReceiveResponse failed".to_string());
    }

    let mut status_code: u32 = 0;
    let mut status_len = std::mem::size_of::<u32>() as u32;
    let mut header_idx: u32 = 0;
    let got_status = unsafe {
        WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            std::ptr::null(),
            (&mut status_code as *mut u32).cast::<c_void>(),
            &mut status_len,
            &mut header_idx,
        )
    };
    if got_status != 0 && !(200..300).contains(&status_code) {
        return Err(format!("HTTP status {status_code} from {host}"));
    }

    let mut body = Vec::with_capacity(4096);
    loop {
        let mut avail: u32 = 0;
        if unsafe { WinHttpQueryDataAvailable(request.0, &mut avail) } == 0 {
            return Err("WinHttpQueryDataAvailable failed".to_string());
        }
        if avail == 0 {
            break;
        }
        let to_read = (avail as usize).min(MAX_RESPONSE_BYTES.saturating_sub(body.len()));
        if to_read == 0 {
            return Err(format!(
                "WinHTTP response exceeded {MAX_RESPONSE_BYTES} byte safety cap"
            ));
        }

        let old_len = body.len();
        body.resize(old_len + to_read, 0);
        let mut read_bytes: u32 = 0;
        let ok = unsafe {
            WinHttpReadData(
                request.0,
                body[old_len..].as_mut_ptr().cast::<c_void>(),
                to_read as u32,
                &mut read_bytes,
            )
        };
        if ok == 0 {
            return Err("WinHttpReadData failed".to_string());
        }
        body.truncate(old_len + read_bytes as usize);
        if read_bytes == 0 {
            break;
        }
    }

    String::from_utf8(body).map_err(|e| format!("invalid UTF-8 HTTP response: {e}"))
}

/// Opt-in Open-Meteo Weather Provider backed by Win32 `WinHttp` and disk caching.
#[derive(Debug, Clone)]
pub struct WinHttpWeatherProvider {
    cache_path: PathBuf,
    cached: Option<WeatherSnapshot>,
}

impl WinHttpWeatherProvider {
    pub fn new(cache_dir: impl AsRef<Path>) -> Self {
        let cache_path = cache_dir.as_ref().join("weather.json");
        let cached = Self::load_cache_from_disk(&cache_path);
        Self { cache_path, cached }
    }

    pub fn cache_path(&self) -> &Path {
        &self.cache_path
    }

    pub fn cached_snapshot(&self) -> Option<&WeatherSnapshot> {
        self.cached.as_ref()
    }

    /// Returns `true` if a cached snapshot exists for the same city and is younger than `refresh_minutes`.
    pub fn is_cache_fresh(
        &self,
        city_name: &str,
        refresh_minutes: u16,
        now_unix_secs: i64,
    ) -> bool {
        let Some(snap) = &self.cached else {
            return false;
        };
        if !city_name.is_empty() && !snap.city_name.eq_ignore_ascii_case(city_name) {
            return false;
        }
        let ttl_secs = i64::from(refresh_minutes.max(1)) * 60;
        now_unix_secs.saturating_sub(snap.fetched_unix_secs) < ttl_secs
    }

    /// Searches cities via Open-Meteo Geocoding API on demand (strictly user-initiated).
    pub fn search_cities(&self, query: &str) -> Result<Vec<WeatherCityMatch>, String> {
        let trimmed = query.trim();
        if trimmed.len() < 2 {
            return Ok(Vec::new());
        }
        let encoded = percent_encode_query(trimmed);
        let path = format!("/v1/search?name={encoded}&count=6&language=en&format=json");
        let body = winhttp_https_get("geocoding-api.open-meteo.com", &path)?;
        parse_open_meteo_geocoding_json(&body)
    }

    /// Fetches the latest weather forecast when `enabled == true` and coordinates are valid.
    /// Returns cached data when within `refresh_minutes` unless `force_refresh == true`.
    /// On network failure, gracefully falls back to cached data (with `is_cached = true`) if available.
    pub fn fetch_forecast(
        &mut self,
        enabled: bool,
        city_name: &str,
        latitude: Option<f64>,
        longitude: Option<f64>,
        refresh_minutes: u16,
        force_refresh: bool,
    ) -> Result<Option<WeatherSnapshot>, String> {
        if !enabled {
            return Ok(None);
        }
        let (Some(lat), Some(lon)) = (latitude, longitude) else {
            return Ok(self.cached.clone());
        };
        if !lat.is_finite() || !lon.is_finite() {
            return Err("invalid weather coordinates".to_string());
        }

        let now_unix = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);

        if !force_refresh && self.is_cache_fresh(city_name, refresh_minutes, now_unix) {
            return Ok(self.cached.clone());
        }

        let path = format!(
            "/v1/forecast?latitude={lat:.4}&longitude={lon:.4}&current=temperature_2m,apparent_temperature,relative_humidity_2m,weather_code,wind_speed_10m,is_day&hourly=temperature_2m,weather_code&forecast_days=2&timezone=auto"
        );
        match winhttp_https_get("api.open-meteo.com", &path) {
            Ok(body) => {
                let snap = parse_open_meteo_forecast_json(&body, city_name)?;
                self.save_cache_to_disk(&snap);
                self.cached = Some(snap.clone());
                Ok(Some(snap))
            }
            Err(err) => {
                debug!("weather fetch failed, falling back to cache if present: {err}");
                if let Some(mut cached) = self.cached.clone() {
                    cached.is_cached = true;
                    Ok(Some(cached))
                } else {
                    Err(err)
                }
            }
        }
    }

    fn load_cache_from_disk(path: &Path) -> Option<WeatherSnapshot> {
        let raw = std::fs::read_to_string(path).ok()?;
        let mut snap: WeatherSnapshot = serde_json::from_str(&raw).ok()?;
        snap.is_cached = true;
        Some(snap)
    }

    fn save_cache_to_disk(&self, snap: &WeatherSnapshot) {
        if let Some(parent) = self.cache_path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Ok(json) = serde_json::to_string_pretty(snap) {
            let _ = std::fs::write(&self.cache_path, json);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percent_encoding_handles_spaces_and_unicode() {
        assert_eq!(percent_encode_query("Ho Chi Minh"), "Ho%20Chi%20Minh");
        assert_eq!(percent_encode_query("Hanoi-VN_1.0~"), "Hanoi-VN_1.0~");
        assert_eq!(percent_encode_query("Hà Nội"), "H%C3%A0%20N%E1%BB%99i");
    }

    #[test]
    fn wmo_weather_codes_map_to_expected_icons_and_labels() {
        assert_eq!(
            map_wmo_weather_code(0, true),
            ("Clear", WeatherIconKind::ClearDay)
        );
        assert_eq!(
            map_wmo_weather_code(0, false),
            ("Clear Night", WeatherIconKind::ClearNight)
        );
        assert_eq!(
            map_wmo_weather_code(2, true),
            ("Partly Cloudy", WeatherIconKind::PartlyCloudy)
        );
        assert_eq!(
            map_wmo_weather_code(3, true),
            ("Overcast", WeatherIconKind::Cloudy)
        );
        assert_eq!(
            map_wmo_weather_code(45, true),
            ("Fog", WeatherIconKind::Fog)
        );
        assert_eq!(
            map_wmo_weather_code(53, true),
            ("Drizzle", WeatherIconKind::Drizzle)
        );
        assert_eq!(
            map_wmo_weather_code(63, true),
            ("Rain", WeatherIconKind::Rain)
        );
        assert_eq!(
            map_wmo_weather_code(73, true),
            ("Snow", WeatherIconKind::Snow)
        );
        assert_eq!(
            map_wmo_weather_code(95, true),
            ("Thunderstorm", WeatherIconKind::Thunderstorm)
        );
        assert!((celsius_to_fahrenheit(0.0) - 32.0).abs() < 1e-5);
        assert!((celsius_to_fahrenheit(100.0) - 212.0).abs() < 1e-5);
    }

    #[test]
    fn open_meteo_geocoding_json_parses_cleanly() {
        let json = r#"{
            "results": [
                {
                    "name": "Ho Chi Minh City",
                    "admin1": "Ho Chi Minh",
                    "country": "Vietnam",
                    "latitude": 10.82302,
                    "longitude": 106.62965
                },
                {
                    "name": "Hanoi",
                    "country": "Vietnam",
                    "latitude": 21.0245,
                    "longitude": 105.84117
                }
            ]
        }"#;
        let matches = parse_open_meteo_geocoding_json(json).unwrap();
        assert_eq!(matches.len(), 2);
        assert_eq!(matches[0].name, "Ho Chi Minh City");
        assert_eq!(matches[0].admin1.as_deref(), Some("Ho Chi Minh"));
        assert_eq!(matches[1].admin1, None);
    }

    #[test]
    fn open_meteo_forecast_json_parses_current_and_next_4_hours() {
        let json = r#"{
            "current": {
                "time": "2026-12-12T15:30",
                "temperature_2m": 30.5,
                "apparent_temperature": 34.2,
                "relative_humidity_2m": 74,
                "wind_speed_10m": 12.4,
                "weather_code": 2,
                "is_day": 1
            },
            "hourly": {
                "time": [
                    "2026-12-12T14:00",
                    "2026-12-12T15:00",
                    "2026-12-12T16:00",
                    "2026-12-12T17:00",
                    "2026-12-12T18:00",
                    "2026-12-12T19:00",
                    "2026-12-12T20:00"
                ],
                "temperature_2m": [31.0, 30.5, 29.8, 28.9, 27.6, 26.8, 26.1],
                "weather_code": [1, 2, 2, 61, 61, 0, 0]
            }
        }"#;
        let snap = parse_open_meteo_forecast_json(json, "Saigon").unwrap();
        assert_eq!(snap.city_name, "Saigon");
        assert!((snap.temp_c - 30.5).abs() < 1e-4);
        assert!((snap.apparent_c - 34.2).abs() < 1e-4);
        assert_eq!(snap.humidity_pct, 74);
        assert!((snap.wind_kmh - 12.4).abs() < 1e-4);
        assert_eq!(snap.condition_label, "Partly Cloudy");
        assert_eq!(snap.icon, WeatherIconKind::PartlyCloudy);
        assert_eq!(snap.hourly.len(), 4);
        assert_eq!(snap.hourly[0].hour_label, "16:00");
        assert_eq!(snap.hourly[1].hour_label, "17:00");
        assert_eq!(snap.hourly[1].icon, WeatherIconKind::Rain);
        assert_eq!(snap.hourly[3].hour_label, "19:00");
        assert_eq!(snap.hourly[3].icon, WeatherIconKind::ClearNight);
    }

    #[test]
    fn weather_disk_cache_loads_and_respects_ttl() {
        let dir = std::env::temp_dir().join(format!(
            "rwe-weather-cache-test-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let snap = WeatherSnapshot {
            city_name: "Tokyo".to_string(),
            temp_c: 14.0,
            apparent_c: 13.0,
            humidity_pct: 55,
            wind_kmh: 9.0,
            weather_code: 0,
            is_day: true,
            condition_label: "Clear".to_string(),
            icon: WeatherIconKind::ClearDay,
            hourly: Vec::new(),
            fetched_unix_secs: 1_700_000_000,
            is_cached: false,
        };
        let cache_file = dir.join("weather.json");
        std::fs::write(&cache_file, serde_json::to_string(&snap).unwrap()).unwrap();

        let provider = WinHttpWeatherProvider::new(&dir);
        assert!(provider.cached_snapshot().is_some());
        assert!(provider.cached_snapshot().unwrap().is_cached);
        assert!(provider.is_cache_fresh("Tokyo", 30, 1_700_000_000 + 600));
        assert!(!provider.is_cache_fresh("Tokyo", 30, 1_700_000_000 + 1800));
        assert!(!provider.is_cache_fresh("Osaka", 30, 1_700_000_000 + 60));

        let _ = std::fs::remove_dir_all(&dir);
    }
}
