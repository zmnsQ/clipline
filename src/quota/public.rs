//! Anonymous announcements from two unofficial reset trackers. A public
//! notice can prompt a personal refresh but never supplies an account value.
use super::{Alert, AlertKind, Context, Duration, Instant, Provider, ViewportId, mpsc, parse_time};
use serde_json::Value;
use std::{collections::VecDeque, sync::Mutex};

const INTERVAL: Duration = Duration::from_secs(180);
const HIGHLIGHT: u64 = 1800;
const ALERT_AGE: u64 = 120;
// A personal change plus two services can occupy several cooldowns.
const PLAN_AGE: u64 = 300;
// Retain server backoff even if the corresponding switch is toggled.
static RETRY: Mutex<[Option<Instant>; 2]> = Mutex::new([None; 2]);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Effect {
    Scheduled,
    Completed,
}

#[derive(Debug, Clone, Copy)]
enum Scope {
    Global,
    Banked,
    Both,
    Partial,
}

impl Scope {
    fn label(self) -> &'static str {
        match self {
            Self::Global => "全局",
            Self::Banked => "储备额度",
            Self::Both => "全局及储备额度",
            Self::Partial => "部分额度",
        }
    }
}

#[derive(Debug)]
struct Event {
    id: String,
    scope: Scope,
    at: u64,
    until: u64,
    precise: bool,
}

fn relevant(record: &Value, provider: Provider) -> Option<Scope> {
    let scope = &record["scope"];
    let mut partial = scope["plans"].as_array().is_some_and(|plans| {
        !plans.is_empty() && !plans.iter().any(|p| p == "all" || p == "unknown")
    });
    if provider == Provider::Antigravity {
        match scope["modelScope"].as_str() {
            Some("gemini" | "all_models" | "unknown") | None => {}
            Some("named")
                if scope["modelIds"].as_array().is_some_and(|ids| {
                    ids.iter().any(|id| {
                        id.as_str()
                            .is_some_and(|s| s == "gemini" || s.starts_with("gemini-"))
                    })
                }) =>
            {
                partial = true
            }
            _ => return None,
        }
    }
    match record["resetType"].as_str()? {
        "global" if partial => Some(Scope::Partial),
        "global" => Some(Scope::Global),
        "banked" => Some(Scope::Banked),
        "global_and_banked" => Some(Scope::Both),
        _ => None,
    }
}

fn event(row: &Value, provider: Provider, kind: Effect) -> Option<Event> {
    let scope = relevant(row, provider)?;
    let id = ["signalId", "id"]
        .into_iter()
        .filter_map(|key| row[key].as_str().map(str::trim))
        .find(|id| !id.is_empty() && id.len() <= 256)?;
    let time = |v: &Value| v.as_str().and_then(parse_time);
    let (at, until, precise) = match kind {
        Effect::Completed if row["kind"] == "reset_completed" => {
            let actual = time(&row["completedAt"]).or_else(|| time(&row["effectiveAt"]));
            let at = actual.or_else(|| time(&row["announcedAt"]))?;
            (at, at, actual.is_some())
        }
        Effect::Scheduled
            if row["kind"] == "reset_scheduled"
                && row["scheduleState"] == "pending"
                && row["completedAt"].is_null()
                && row["scheduleBasis"] == "explicit"
                && row["scheduleTimingSource"] != "fallback" =>
        {
            let window = &row["scheduleWindow"];
            let precise =
                row["schedulePrecision"] == "datetime" && row["scheduleConstraint"].is_null();
            let start = time(&window["startAt"]).or_else(|| {
                if precise {
                    time(&row["effectiveAt"])
                } else {
                    None
                }
            })?;
            let end = time(&window["endAt"]).or_else(|| precise.then_some(start))?;
            if end < start {
                return None;
            }
            (start, end, precise && start == end)
        }
        _ => return None,
    };
    Some(Event {
        id: id.into(),
        scope,
        at,
        until,
        precise,
    })
}

#[derive(PartialEq, Eq)]
struct Timing {
    start: u64,
    end: u64,
    precise: bool,
}

impl Event {
    fn timetable(&self, stamp: u64) -> String {
        if !self.precise {
            if self.at <= stamp {
                return "已到排期，具体时间待定".into();
            }
            // Date-level windows are whole days in the tracker's time
            // zone. Do not turn the start of that day into a countdown.
            let midpoint = self.at + (self.until - self.at) / 2;
            if (23 * 3600..=25 * 3600).contains(&(self.until - self.at))
                && let Ok(day) = time::OffsetDateTime::from_unix_timestamp(midpoint as i64)
            {
                return format!("{} 月 {} 日，具体时间待定", day.month() as u8, day.day());
            }
            return "具体时间待定".into();
        }
        let seconds = self.at.saturating_sub(stamp);
        if seconds == 0 {
            return "已到预计时间，等待确认".into();
        }
        if seconds < 60 {
            return "预计不到 1 分钟后重置".into();
        }
        let minutes = seconds.div_ceil(60);
        let time = match minutes {
            0..60 => format!("{minutes} 分钟"),
            60..1440 => match minutes % 60 {
                0 => format!("{} 小时", minutes / 60),
                rest => format!("{} 小时 {rest} 分钟", minutes / 60),
            },
            _ => match minutes / 60 % 24 {
                0 => format!("{} 天", minutes / 1440),
                rest => format!("{} 天 {rest} 小时", minutes / 1440),
            },
        };
        format!("预计 {time} 后重置")
    }
}

#[derive(Default, Debug)]
struct Status {
    latest: Option<Event>,
    planned: Option<Event>,
}

#[derive(Clone, Copy, Debug)]
enum Failure {
    Unavailable,
    Limited(Duration),
}

impl Failure {
    fn delay(self) -> Duration {
        match self {
            Self::Limited(d) => d,
            Self::Unavailable => INTERVAL,
        }
    }
}

fn decode(
    provider: Provider,
    code: u16,
    retry: Option<u64>,
    bytes: &[u8],
) -> Result<Status, Failure> {
    if code == 429 {
        let body = serde_json::from_slice::<Value>(bytes)
            .ok()
            .and_then(|v| v["retryAfter"].as_u64());
        let seconds = retry
            .into_iter()
            .chain(body)
            .max()
            .unwrap_or(600)
            .clamp(INTERVAL.as_secs(), 86400);
        return Err(Failure::Limited(Duration::from_secs(seconds)));
    }
    if code != 200 {
        return Err(Failure::Unavailable);
    }
    let root: Value = serde_json::from_slice(bytes).map_err(|_| Failure::Unavailable)?;
    let data = &root["data"];
    if root["ok"] != true
        || !data.is_object()
        || !["latestGlobal", "latestBanked", "nextScheduled"]
            .iter()
            .any(|key| data.get(key).is_some())
    {
        return Err(Failure::Unavailable);
    }
    let latest = ["latestBanked", "latestGlobal"]
        .into_iter()
        .filter_map(|key| event(&data[key], provider, Effect::Completed))
        .max_by_key(|e| e.at);
    let planned = event(&data["nextScheduled"], provider, Effect::Scheduled);
    Ok(Status { latest, planned })
}

fn fetch(provider: Provider) -> Result<Status, Failure> {
    let (index, endpoint) = match provider {
        Provider::Codex => (0, "https://didcodexreset.com/openapi/v1/status"),
        Provider::Antigravity => (1, "https://agyreset.com/openapi/v1/status"),
        _ => return Err(Failure::Unavailable),
    };
    if let Some(d) = RETRY
        .lock()
        .ok()
        .and_then(|r| r[index])
        .and_then(|t| t.checked_duration_since(Instant::now()))
    {
        return Err(Failure::Limited(d));
    }
    #[allow(
        deprecated,
        reason = "The ring backend is available on all three desktop targets"
    )]
    let tls = ureq::tls::TlsConfig::builder()
        .root_certs(ureq::tls::RootCerts::PlatformVerifier)
        .unversioned_rustls_crypto_provider(rustls::crypto::ring::default_provider().into())
        .build();
    let client = ureq::Agent::config_builder()
        .tls_config(tls)
        .https_only(true)
        .max_redirects(0)
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_secs(10)))
        .build()
        .new_agent();
    let mut response = client
        .get(endpoint)
        .header("Accept", "application/json")
        .call()
        .map_err(|_| Failure::Unavailable)?;
    let code = response.status().as_u16();
    let retry = response
        .headers()
        .get("Retry-After")
        .and_then(|h| h.to_str().ok()?.parse().ok());
    let body = response
        .body_mut()
        .with_config()
        .limit(128 * 1024)
        .read_to_vec()
        .unwrap_or_default();
    let result = decode(provider, code, retry, &body);
    if let Err(Failure::Limited(d)) = &result
        && let Ok(mut delays) = RETRY.lock()
    {
        delays[index] = Instant::now().checked_add(*d);
    }
    result
}

#[derive(Default)]
pub(super) struct Feed {
    status: Option<Status>,
    failure: Option<Failure>,
    next: Option<Instant>,
    waiting: Option<mpsc::Receiver<Result<Status, Failure>>>,
    seen: VecDeque<String>,
    plans: VecDeque<(String, Timing)>,
    completed: Option<u64>,
    scheduled: Option<(u64, bool)>,
    received: u64,
}

impl Feed {
    fn apply(&mut self, status: Status, stamp: u64) -> bool {
        let first = self.status.is_none();
        let previous = self.status.replace(status).unwrap_or_default();
        self.received = stamp;
        self.failure = None;
        // One response may contain a confirmed reset and the next plan.
        // Their lifetimes, deduplication keys and notification slots differ.
        let current = self.status.as_ref().unwrap();
        let mut refresh = false;
        match current
            .latest
            .as_ref()
            .filter(|e| e.at <= stamp && stamp - e.at < HIGHLIGHT)
        {
            Some(e) if !self.seen.contains(&e.id) => {
                if self.seen.len() >= 16 {
                    self.seen.pop_front();
                }
                self.seen.push_back(e.id.clone());
                refresh = !first || stamp - e.at <= INTERVAL.as_secs();
                self.completed = refresh.then_some(stamp);
            }
            Some(e) if previous.latest.is_some_and(|old| old.id == e.id) => {}
            _ => self.completed = None,
        }
        if let Some(e) = current.planned.as_ref().filter(|e| stamp <= e.until) {
            let timing = Timing {
                start: e.at,
                end: e.until,
                precise: e.precise,
            };
            if let Some((_, old)) = self.plans.iter_mut().find(|(id, _)| id == &e.id) {
                if *old != timing {
                    *old = timing;
                    self.scheduled = Some((stamp, true));
                } else if previous.planned.is_none_or(|old| old.id != e.id) {
                    self.scheduled = None;
                }
            } else {
                if self.plans.len() >= 16 {
                    self.plans.pop_front();
                }
                self.plans.push_back((e.id.clone(), timing));
                self.scheduled = Some((stamp, false));
            }
        } else {
            self.scheduled = None;
        }
        refresh
    }

    fn latest(&self, stamp: u64) -> Option<&Event> {
        let event = self.status.as_ref()?.latest.as_ref()?;
        (event.at <= stamp && stamp - event.at < HIGHLIGHT).then_some(event)
    }

    fn planned(&self, stamp: u64) -> Option<&Event> {
        self.status
            .as_ref()?
            .planned
            .as_ref()
            .filter(|e| stamp <= e.until)
    }

    fn ready(&self, stamp: u64) -> Option<Effect> {
        let fresh = |t, ttl| stamp >= t && stamp - t < ttl;
        if self.completed.is_some_and(|t| fresh(t, ALERT_AGE)) && self.latest(stamp).is_some() {
            Some(Effect::Completed)
        } else if self.scheduled.is_some_and(|(t, _)| fresh(t, PLAN_AGE))
            && self.planned(stamp).is_some()
        {
            Some(Effect::Scheduled)
        } else {
            None
        }
    }

    pub(super) fn tick(
        &mut self,
        ctx: &Context,
        provider: Provider,
        instant: Instant,
        stamp: u64,
    ) -> bool {
        if !matches!(provider, Provider::Codex | Provider::Antigravity) {
            return false;
        }
        let mut changed = false;
        if let Some(rx) = &self.waiting {
            let result = match rx.try_recv() {
                Ok(result) => result,
                Err(mpsc::TryRecvError::Empty) => return false,
                Err(mpsc::TryRecvError::Disconnected) => Err(Failure::Unavailable),
            };
            self.waiting = None;
            match result {
                Ok(status) => changed = self.apply(status, stamp),
                Err(e) => self.failure = Some(e),
            }
            self.next = Some(instant + self.failure.map_or(INTERVAL, Failure::delay));
        }
        if let Some(next) = self.next.filter(|t| *t > instant) {
            ctx.request_repaint_after(next - instant);
            return changed;
        }
        let (tx, rx) = mpsc::channel();
        let wake = ctx.clone();
        if std::thread::Builder::new()
            .name("clipline-public-reset".to_owned())
            .spawn(move || {
                if tx.send(fetch(provider)).is_ok() {
                    wake.request_repaint_of(ViewportId::ROOT);
                }
            })
            .is_ok()
        {
            self.waiting = Some(rx);
        } else {
            self.failure = Some(Failure::Unavailable);
            self.next = Some(instant + INTERVAL);
            ctx.request_repaint_after(INTERVAL);
        }
        changed
    }

    pub(super) fn effect(&self, stamp: u64) -> Option<Effect> {
        if stamp < self.received || stamp - self.received > 600 {
            return None;
        }
        self.ready(stamp)
            .or_else(|| self.latest(stamp).map(|_| Effect::Completed))
            .or_else(|| self.planned(stamp).map(|_| Effect::Scheduled))
    }

    pub(super) fn summary(&self, stamp: u64) -> String {
        match self.failure {
            Some(Failure::Limited(_)) => return "平台动态限流，稍后自动重试".into(),
            Some(Failure::Unavailable) => return "平台动态暂不可用".into(),
            None => {}
        }
        let Some(status) = &self.status else {
            return "正在查询平台动态…".into();
        };
        if self.effect(stamp) != Some(Effect::Completed)
            && let Some(e) = &status.planned
            && stamp <= e.until
        {
            return format!("{} · {}", e.scope.label(), e.timetable(stamp));
        }
        if let Some(e) = &status.latest
            && e.at <= stamp
        {
            let verb = if e.precise { "重置" } else { "重置公告" };
            return format!("{}{} · {}前", e.scope.label(), verb, relative(stamp - e.at));
        }
        "暂无平台重置动态".into()
    }

    pub(super) fn pending(&self, stamp: u64) -> bool {
        self.ready(stamp).is_some()
    }

    pub(super) fn clear_completed(&mut self) {
        self.completed = None;
    }

    pub(super) fn clear_alert(&mut self) {
        self.clear_completed();
        self.scheduled = None;
    }

    pub(super) fn take_alert(&mut self, index: usize, stamp: u64) -> Option<Alert> {
        let title = match index {
            0 => "Codex · 平台动态",
            1 => "Antigravity · 平台动态",
            _ => return None,
        };
        let (kind, text) = match self.ready(stamp)? {
            Effect::Scheduled => {
                let (_, changed) = self.scheduled.take()?;
                let event = self.planned(stamp)?;
                let label = event.scope.label();
                let lead = if changed {
                    "重置改期啦！"
                } else {
                    "重置有新排期啦！"
                };
                (
                    AlertKind::Scheduled,
                    format!("{label}{lead}\n{}。", event.timetable(stamp)),
                )
            }
            Effect::Completed => {
                self.clear_completed();
                let label = self.latest(stamp)?.scope.label();
                (AlertKind::Completed, format!("{label}已重置，去看看吧"))
            }
        };
        Some(Alert {
            title: title.into(),
            text,
            kind,
            provider: index,
        })
    }

    #[cfg(test)]
    pub(super) fn simulated(provider: Provider, body: &[u8], stamp: u64) -> Self {
        let mut feed = Self {
            next: Some(Instant::now() + INTERVAL),
            ..Self::default()
        };
        feed.apply(decode(provider, 200, None, body).unwrap(), stamp);
        feed
    }
}

fn relative(seconds: u64) -> String {
    match seconds {
        0..60 => "不到 1 分钟".into(),
        60..3600 => format!("{} 分钟", seconds / 60),
        3600..86400 => format!("{} 小时", seconds / 3600),
        _ => format!("{} 天", seconds / 86400),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const NOW: u64 = 1_767_225_600;
    const START: &str = "2026-01-01T00:00:00Z";

    fn sample(id: &str, scope: &str) -> Value {
        json!({"signalId":id, "id":"origin", "kind":"reset_completed",
            "resetType":scope, "completedAt":START})
    }

    fn status(p: Provider, data: Value) -> Status {
        let bytes = serde_json::to_vec(&json!({"ok":true,"data":data})).unwrap();
        decode(p, 200, None, &bytes).unwrap()
    }

    #[test]
    fn a_changed_origin_does_not_replay_a_confirmed_signal() {
        let p = Provider::Codex;
        let mut feed = Feed::default();
        let mut event = sample("first", "global_and_banked");
        let data = |record: &Value| status(p, json!({"latestGlobal":record,"latestBanked":record}));
        assert!(feed.apply(data(&event), NOW));
        assert_eq!(feed.effect(NOW), Some(Effect::Completed));
        let alert = feed.take_alert(0, NOW).unwrap();
        assert_eq!(alert.kind, AlertKind::Completed);
        assert!(alert.text.contains("全局及储备额度"));
        assert!(!feed.pending(NOW));
        event["id"] = json!("edited");
        assert!(!feed.apply(data(&event), NOW + 90));
        assert!(feed.take_alert(0, NOW + 90).is_none());
        assert_eq!(feed.effect(NOW + 1900), None);
    }

    #[test]
    fn no_replay_of_history_or_expired_messages() {
        let body = json!({"ok":true,"data":{"latestGlobal":sample("old","global")}}).to_string();
        let mut feed = Feed::simulated(Provider::Codex, body.as_bytes(), NOW + 900);
        assert!(feed.summary(NOW + 900).contains("15 分钟前"));
        assert!(!feed.pending(NOW + 900));
        let mut bank = sample("", "banked");
        bank["completedAt"] = json!("2026-01-01T00:16:00Z");
        let current = || status(Provider::Codex, json!({"latestBanked":bank}));
        assert!(feed.apply(current(), NOW + 960));
        assert!(feed.summary(NOW + 960).contains("储备额度"));
        assert!(feed.pending(NOW + 960));
        assert!(!feed.pending(NOW + 1080));
        assert!(!feed.apply(current(), NOW + 1140));
    }

    #[test]
    fn a_pending_schedule_never_becomes_a_completion_on_its_own() {
        let mut e = json!({"id":"planned","kind":"reset_scheduled","resetType":"global",
            "scheduleBasis":"explicit","schedulePrecision":"datetime","scheduleState":"pending",
            "scheduleWindow":{"startAt":START,"endAt":START}});
        let data = |event: &Value| status(Provider::Codex, json!({"nextScheduled":event}));
        let mut feed = Feed::default();
        assert!(!feed.apply(data(&e), NOW - 600));
        assert_eq!(feed.effect(NOW - 600), Some(Effect::Scheduled));
        assert_eq!(
            feed.take_alert(0, NOW - 600).unwrap().kind,
            AlertKind::Scheduled
        );
        assert!(feed.summary(NOW - 600).contains("预计"));
        assert_eq!(feed.effect(NOW + 1), None);
        for state in ["elapsed", "fulfilled", "unknown"] {
            e["scheduleState"] = json!(state);
            assert!(data(&e).planned.is_none());
        }
        e["scheduleState"] = json!("pending");
        e["scheduleBasis"] = json!("contextual_inference");
        assert!(data(&e).planned.is_none());
        assert!(feed.apply(
            status(
                Provider::Codex,
                json!({"latestGlobal":sample("planned","global")})
            ),
            NOW + 5
        ));
        assert_eq!(
            feed.take_alert(0, NOW + 5).unwrap().kind,
            AlertKind::Completed
        );
    }

    fn plan(start: &str) -> Value {
        json!({"signalId":"plan-a","id":"post-1","kind":"reset_scheduled","resetType":"global",
            "scheduleBasis":"explicit","schedulePrecision":"datetime","scheduleState":"pending",
            "scheduleWindow":{"startAt":start, "endAt":start}})
    }

    #[test]
    fn distant_plans_arrive_once_and_actual_rescheduling_is_a_new_alert() {
        let mut feed = Feed::default();
        let planned = |e: &Value| status(Provider::Codex, json!({"nextScheduled":e}));
        let mut e = plan("2026-01-02T03:00:00Z");
        assert!(!feed.apply(planned(&e), NOW));
        assert_eq!(feed.effect(NOW), Some(Effect::Scheduled));
        let message = feed.take_alert(0, NOW).unwrap();
        assert!(message.text.contains("新排期"));
        assert!(message.text.contains("1 天 3 小时"));
        e["id"] = json!("post-2");
        feed.apply(planned(&e), NOW + 180);
        assert!(!feed.pending(NOW + 180));
        e = plan("2026-01-04T03:00:00Z");
        feed.apply(planned(&e), NOW + 360);
        let changed = feed.take_alert(0, NOW + 360).unwrap();
        assert!(changed.text.contains("改期"));
        assert!(changed.text.contains("3 天"));
        let near = NOW + 75 * 3600 - 30;
        feed.apply(planned(&e), near);
        assert!(feed.summary(near).contains("不到 1 分钟"));
        assert_eq!(feed.effect(near), Some(Effect::Scheduled));
        assert!(!feed.pending(near));
        assert_eq!(feed.effect(near + 31), None);
    }

    #[test]
    fn date_only_is_not_a_countdown_and_withdrawn_plans_are_silent() {
        let mut e = plan("2026-01-03T08:00:00Z");
        e["schedulePrecision"] = json!("date");
        e["scheduleWindow"]["endAt"] = json!("2026-01-04T08:00:00Z");
        let mut feed = Feed::default();
        let planned = |e: &Value| status(Provider::Codex, json!({"nextScheduled":e}));
        feed.apply(planned(&e), NOW);
        let msg = feed.take_alert(0, NOW).unwrap();
        assert!(msg.text.contains("1 月 3 日，具体时间待定"));
        assert!(!msg.text.contains("小时"));
        feed.apply(planned(&plan("2026-01-05T00:00:00Z")), NOW + 180);
        assert!(feed.pending(NOW + 180));
        feed.apply(planned(&Value::Null), NOW + 181);
        assert!(!feed.pending(NOW + 181));
        assert_eq!(feed.effect(NOW + 181), None);
    }

    #[test]
    fn personal_refill_only_dismisses_the_completion_not_the_next_schedule() {
        let both = || {
            status(
                Provider::Antigravity,
                json!({"latestGlobal":sample("done","global"),
                    "nextScheduled":plan("2026-01-02T03:00:00Z")}),
            )
        };
        for clear_personal in [true, false] {
            let mut feed = Feed::default();
            assert!(feed.apply(both(), NOW));
            if clear_personal {
                feed.clear_completed();
            } else {
                assert_eq!(feed.take_alert(1, NOW).unwrap().kind, AlertKind::Completed);
            }
            assert!(!feed.apply(both(), NOW + 180));
            assert!(feed.pending(NOW + 225));
            assert!(!feed.pending(NOW + 300));
            assert_eq!(
                feed.take_alert(1, NOW + 225).unwrap().kind,
                AlertKind::Scheduled
            );
            assert!(!feed.pending(NOW + 226));
        }
    }

    #[test]
    fn antigravity_filters_unrelated_models_and_never_echoes_the_original_post() {
        let mut e = sample("s", "global");
        e["text"] = json!("free form message");
        e["scope"] = json!({"modelScope":"third_party"});
        let data = |event: &Value| status(Provider::Antigravity, json!({"latestGlobal":event}));
        assert!(data(&e).latest.is_none());
        e["scope"] = json!({"modelScope":"named","modelIds":["claude"]});
        assert!(data(&e).latest.is_none());
        e["scope"] = json!({"modelScope":"named","modelIds":["gemini-pro"]});
        let mut feed = Feed::default();
        assert!(feed.apply(data(&e), NOW));
        let notice = feed.take_alert(1, NOW).unwrap();
        assert!(notice.title.contains("Antigravity"));
        assert!(notice.text.starts_with("部分额度"));
        assert!(!notice.text.contains("free form"));
    }

    #[test]
    fn backoff_observes_both_server_delays_and_does_not_poll_each_frame() {
        let p = Provider::Codex;
        let delay = |header, body| decode(p, 429, header, body).unwrap_err().delay().as_secs();
        assert_eq!(delay(Some(320), br#"{"retryAfter":400}"#), 400);
        assert_eq!(delay(Some(780), b""), 780);
        assert!(delay(None, b"") >= 180);
        assert!(decode(p, 200, None, br#"{"ok":false,"data":{}}"#).is_err());
        let (tx, rx) = mpsc::channel();
        tx.send(Err(Failure::Limited(Duration::from_secs(700))))
            .unwrap();
        let mut feed = Feed {
            waiting: Some(rx),
            ..Feed::default()
        };
        let ctx = Context::default();
        let instant = Instant::now();
        for sec in [0, 1, 179, 310, 699] {
            assert!(!feed.tick(&ctx, p, instant + Duration::from_secs(sec), NOW + sec));
            assert!(feed.waiting.is_none());
            assert!(feed.summary(NOW + sec).contains("限流"));
        }
    }

    #[test]
    #[ignore = "Makes one anonymous HTTPS request to each public status endpoint"]
    fn live_public_status() {
        for p in [Provider::Codex, Provider::Antigravity] {
            let reply = fetch(p).unwrap();
            eprintln!(
                "{p:?} latest {:?}, scheduled {:?}",
                reply.latest.map(|e| e.at),
                reply.planned.map(|e| e.at)
            );
        }
    }
}
