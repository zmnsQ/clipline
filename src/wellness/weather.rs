//! Open-Meteo's non-commercial endpoints. No location lookup, API key,
//! cookies or local request logs. Call only from the opt-in weather worker.
use super::{City, Forecast};
use serde_json::Value;
use std::time::Duration;

const UNAVAILABLE: &str = "天气服务暂时不可用";
const INCOMPLETE: &str = "天气数据暂不完整";

fn get(endpoint: &str) -> Result<Value, String> {
    #[allow(
        deprecated,
        reason = "Match the platform verifier used for public status feeds"
    )]
    let tls = ureq::tls::TlsConfig::builder()
        .root_certs(ureq::tls::RootCerts::PlatformVerifier)
        .unversioned_rustls_crypto_provider(rustls::crypto::ring::default_provider().into())
        .build();
    let agent = ureq::Agent::config_builder()
        .tls_config(tls)
        .https_only(true)
        .max_redirects(0)
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_secs(10)))
        .build()
        .new_agent();
    let mut response = agent
        .get(endpoint)
        .header("Accept", "application/json")
        .call()
        .map_err(|_| UNAVAILABLE)?;
    match response.status().as_u16() {
        200 => (),
        429 => return Err("天气请求过于频繁，请稍后重试".into()),
        _ => return Err(UNAVAILABLE.into()),
    }
    let bytes = response
        .body_mut()
        .with_config()
        .limit(128 * 1024)
        .read_to_vec()
        .map_err(|_| UNAVAILABLE)?;
    serde_json::from_slice(&bytes).map_err(|_| INCOMPLETE.into())
}

fn valid(lat: f64, lon: f64) -> bool {
    (-90.0..=90.0).contains(&lat) && (-180.0..=180.0).contains(&lon)
}

pub(super) fn search(name: &str) -> Result<Vec<City>, String> {
    let query = name.trim();
    if !(2..=64).contains(&query.chars().count()) || query.chars().any(char::is_control) {
        return Err("请输入 2 至 64 个字符的城市名".into());
    }
    let encoded = url::form_urlencoded::byte_serialize(query.as_bytes()).collect::<String>();
    let json = get(&format!(
        "https://geocoding-api.open-meteo.com/v1/search?name={encoded}&count=10&language=zh&format=json"
    ))?;
    Ok(cities(&json))
}

fn cities(json: &Value) -> Vec<City> {
    let mut result = Vec::new();
    for item in json["results"].as_array().into_iter().flatten() {
        let (Some(lat), Some(lon)) = (item["latitude"].as_f64(), item["longitude"].as_f64()) else {
            continue;
        };
        let field = |key: &str| item[key].as_str().unwrap_or_default().trim();
        let name = field("name");
        if name.is_empty() || !valid(lat, lon) {
            continue;
        }
        // Small places often have identical names. Distinguish their regions,
        // but avoid repeating e.g. 上海 and 上海市 in the same label.
        let region = field("admin1");
        let country = field("country");
        let suffix =
            if region.is_empty() || region.trim_end_matches('市') == name.trim_end_matches('市') {
                country
            } else {
                region
            };
        let name = if suffix.is_empty() || suffix == name {
            name.to_owned()
        } else {
            format!("{name} · {suffix}")
        };
        if name.chars().any(char::is_control)
            || name.chars().count() > 96
            || result.iter().any(|other: &City| other.name == name)
        {
            continue;
        }
        result.push(City { name, lat, lon });
        if result.len() == 3 {
            break;
        }
    }
    result
}

pub(super) fn forecast(city: &City) -> Result<Forecast, String> {
    if !valid(city.lat, city.lon) {
        return Err("请重新选择城市".into());
    }
    let json = get(&format!(
        "https://api.open-meteo.com/v1/forecast?latitude={:.4}&longitude={:.4}&current=temperature_2m&hourly=temperature_2m,precipitation_probability,weather_code,wind_gusts_10m&daily=sunset&timeformat=unixtime&timezone=auto&forecast_days=2",
        city.lat, city.lon
    ))?;
    parse(&json).ok_or_else(|| INCOMPLETE.into())
}

// A forecast indicator, not an official warning. Pick the most serious WMO
// condition in the window. 62 km/h is the start of Beaufort force 8.
fn risk(code: u64, gust: f64) -> Option<(u8, &'static str)> {
    match code {
        96 | 99 => Some((6, "雷暴伴冰雹")),
        95 => Some((5, "雷暴")),
        56 | 57 | 66 | 67 => Some((4, "冻雨")),
        75 | 86 => Some((3, "大雪")),
        65 | 82 => Some((2, "强降雨")),
        _ if gust >= 62.0 => Some((1, "强阵风")),
        _ => None,
    }
}

fn temperature(v: &Value) -> Option<f32> {
    v.as_f64()
        .filter(|t| (-100.0..=70.0).contains(t))
        .map(|t| t as f32)
}

fn parse(json: &Value) -> Option<Forecast> {
    let stamp = json["current"]["time"].as_u64()?;
    let offset = json["utc_offset_seconds"]
        .as_i64()
        .filter(|v| (-50400..=50400).contains(v))?;
    let day = stamp.checked_add_signed(offset)? / 86400;
    let temp = temperature(&json["current"]["temperature_2m"])?;
    let hourly = &json["hourly"];
    let times = hourly["time"].as_array()?;
    // Hourly precipitation refers to the preceding hour. The next boundary
    // is therefore the first useful sample, including after local midnight.
    let first = times
        .iter()
        .position(|t| t.as_u64().is_some_and(|t| t > stamp))?;
    let mut previous = stamp;
    let mut low = temp;
    let mut rain = 0;
    let mut worst = None;
    for i in first..first + 6 {
        let at = times.get(i)?.as_u64()?;
        if !(1..=3600).contains(&at.checked_sub(previous)?) {
            return None;
        }
        previous = at;
        low = low.min(temperature(&hourly["temperature_2m"][i])?);
        if i < first + 3 {
            let chance = hourly["precipitation_probability"][i]
                .as_u64()
                .filter(|v| *v <= 100)?;
            rain = rain.max(chance as u8);
            let code = hourly["weather_code"][i].as_u64()?;
            let gust = hourly["wind_gusts_10m"][i].as_f64()?;
            worst = worst.max(risk(code, gust));
        }
    }
    // Unix timestamps are already UTC. Offset applies only to the day key.
    // Polar day/night can legitimately have no upcoming sunset.
    let sunset = json["daily"]["sunset"]
        .as_array()?
        .iter()
        .filter_map(Value::as_u64)
        .filter(|t| *t > stamp)
        .min()
        .unwrap_or_default();
    Some(Forecast {
        temp,
        drop_c: temp - low,
        rain,
        severe: worst.map(|(_, v)| v.to_owned()),
        sunset,
        day,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn city_search_validates_deduplicates_and_caps_display_choices() {
        let found = cities(&json!({"results":[
            {"name":"无效","latitude":91,"longitude":0},
            {"name":"上海","admin1":"上海市","country":"中国","latitude":31,"longitude":121},
            {"name":"上海","admin1":"上海市","country":"中国","latitude":31,"longitude":121},
            {"name":"上海","admin1":"浙江","latitude":29,"longitude":121},
            {"name":"上海","admin1":"云南","latitude":27,"longitude":100},
            {"name":"上海","admin1":"四川","latitude":30,"longitude":101}
        ]}));
        assert_eq!(found.len(), 3);
        assert_eq!(found[0].name, "上海 · 中国");
        assert_eq!(found[1].name, "上海 · 浙江");
        assert!(search(" ").is_err());
        assert!(search("a\nb").is_err());
    }

    fn sample() -> Value {
        json!({"current":{"time":85500,"temperature_2m":22.0},"utc_offset_seconds":3600,
            "hourly":{"time":[82800,86400,90000,93600,97200,100800,104400,108000],
                "temperature_2m":[-1,21,20,19,18,17,16,-2],
                "precipitation_probability":[100,4,90,20,99],
                "weather_code":[99,1,95,65,99],"wind_gusts_10m":[0,65,20,3,0]},
            "daily":{"sunset":[65000,151400]}})
    }

    #[test]
    fn actual_utc_hours_cross_midnight_but_day_key_uses_the_selected_city() {
        let forecast = parse(&sample()).unwrap();
        assert_eq!(forecast.day, 1);
        assert_eq!(forecast.drop_c, 6.);
        assert_eq!(forecast.rain, 90);
        assert_eq!(forecast.severe.as_deref(), Some("雷暴"));
        assert_eq!(forecast.sunset, 151400);
    }

    #[test]
    fn missing_sunsets_are_valid_but_corrupt_hourly_data_never_triggers_an_alert() {
        let mut data = sample();
        data["daily"]["sunset"] = json!([null, null]);
        assert_eq!(parse(&data).unwrap().sunset, 0);
        data["hourly"]["precipitation_probability"][1] = json!(101);
        assert!(parse(&data).is_none());
        assert_eq!(risk(0, 62.), Some((1, "强阵风")));
        assert_eq!(risk(0, 61.), None);
        assert_eq!(risk(86, 10.), Some((3, "大雪")));
    }
}
