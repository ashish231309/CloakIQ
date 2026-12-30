//! The rules that decide which AI provider answers a request.
//!
//! Ported from `src/lib/ai/` (`index.ts`, `health.ts`, `speed.ts` and the
//! constants of `measure.ts`): the order providers are tried in, the model a
//! stand-in answers with, the memory of providers that failed with a status
//! that will not fix itself, and the measured speeds. The network clients
//! are not here; this is the part that takes nothing but settings and
//! measurements.
//!
//! `tests/ai_parity.rs` checks every function against what the TypeScript
//! produced for a fixed set of requests.

use std::cmp::Ordering;
use std::collections::BTreeMap;

use crate::catalog::{Provider, FALLBACK_ORDER};
use crate::text;

/// Measured time to the first token in milliseconds, keyed `"provider:model"`.
pub type ModelSpeed = BTreeMap<String, f64>;
/// When each `"provider:model"` was measured, in epoch milliseconds.
pub type ModelSpeedAt = BTreeMap<String, f64>;
/// The quality tier of a model: 1 is lite, 2 standard, 3 flagship or router.
pub type ModelQuality = BTreeMap<String, u8>;
/// The API key of every provider the user has entered.
pub type ApiKeys = BTreeMap<Provider, String>;

/// Below this many milliseconds a model is "Fast".
pub const FAST_MAX_MS: f64 = 800.0;
/// Up to this many milliseconds a model is "Balanced"; above it, "Slow".
pub const BALANCED_MAX_MS: f64 = 1600.0;
/// How long a measurement is trusted when it decides which model answers.
pub const MEASUREMENT_MAX_AGE_MS: f64 = 7.0 * 24.0 * 60.0 * 60.0 * 1000.0;
/// How long a provider that failed with a sticky status is tried last.
pub const UNHEALTHY_WINDOW_MS: f64 = 10.0 * 60.0 * 1000.0;
/// A second request is started when no first token has arrived after this.
pub const HEDGE_AFTER_MS: u64 = 3000;
/// The prompt a model's speed is measured with.
pub const MEASURE_PROMPT: &str = "Reply with the single word: ok";
/// The most tokens a measurement asks for.
pub const MEASURE_MAX_TOKENS: u32 = 16;
/// The most models of one provider that are measured.
pub const MEASURE_MAX_MODELS: usize = 24;
/// The pause between two measurements, so they do not rate-limit each other.
pub const MEASURE_GAP_MS: u64 = 150;
/// How long one measurement waits for the first token.
pub const MEASURE_TIMEOUT_MS: u64 = 8000;
/// The most tokens an answer asks for when the caller does not say.
pub const DEFAULT_MAX_TOKENS: u32 = 4096;

/// What an unmeasured model sorts like: after every measured one.
const NO_MEASUREMENT: f64 = 9_007_199_254_740_991.0;

/// How fast a model was measured to be.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpeedBand {
    Fast,
    Balanced,
    Slow,
    Unknown,
}

impl SpeedBand {
    /// The name the band is stored and sent under.
    pub fn name(self) -> &'static str {
        match self {
            SpeedBand::Fast => "fast",
            SpeedBand::Balanced => "balanced",
            SpeedBand::Slow => "slow",
            SpeedBand::Unknown => "unknown",
        }
    }

    /// The band with this name, if there is one.
    pub fn from_name(name: &str) -> Option<SpeedBand> {
        match name {
            "fast" => Some(SpeedBand::Fast),
            "balanced" => Some(SpeedBand::Balanced),
            "slow" => Some(SpeedBand::Slow),
            "unknown" => Some(SpeedBand::Unknown),
            _ => None,
        }
    }

    /// The band as it is shown to the user.
    pub fn label(self) -> &'static str {
        match self {
            SpeedBand::Fast => "Fast",
            SpeedBand::Balanced => "Balanced",
            SpeedBand::Slow => "Slow",
            SpeedBand::Unknown => "Not measured",
        }
    }
}

/// The key a model's measurement is stored under.
pub fn speed_key(provider: &str, model: &str) -> String {
    format!("{provider}:{model}")
}

/// The band a measurement falls in. A missing or unusable number has none.
pub fn speed_band(ms: Option<f64>) -> SpeedBand {
    match ms {
        Some(ms) if ms.is_finite() && ms < FAST_MAX_MS => SpeedBand::Fast,
        Some(ms) if ms.is_finite() && ms <= BALANCED_MAX_MS => SpeedBand::Balanced,
        Some(ms) if ms.is_finite() => SpeedBand::Slow,
        _ => SpeedBand::Unknown,
    }
}

/// `"Fast · 420 ms"` / `"Slow · 2.1 s"` / `"Not measured"`.
pub fn speed_label(ms: Option<f64>) -> String {
    let Some(ms) = ms.filter(|ms| ms.is_finite()) else {
        return SpeedBand::Unknown.label().to_string();
    };
    let value = if ms < 1000.0 {
        format!("{} ms", round_to_integer(ms))
    } else {
        format!("{} s", to_fixed_1(ms / 1000.0))
    };
    format!("{} · {}", speed_band(Some(ms)).label(), value)
}

/// The measurement of one model, when there is a usable one.
pub fn get_model_speed(speed: Option<&ModelSpeed>, provider: &str, model: &str) -> Option<f64> {
    speed?
        .get(&speed_key(provider, model))
        .copied()
        .filter(|ms| ms.is_finite())
}

/// One band of a provider's models.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelGroup {
    /// `"Fastest"`, `"Balanced"` or `"Most capable"`.
    pub label: &'static str,
    pub models: Vec<String>,
}

/// A provider's models in three bands: the lite ones are the Fastest, the
/// standard ones Balanced, the flagship or router ones Most capable. Inside
/// a band the measured models come first, fastest first; unmeasured ones
/// keep their listed order at the end. Bands without a model are left out.
///
/// Without a `provider` no model counts as measured.
pub fn group_models_by_tier(
    models: &[&str],
    quality: Option<&ModelQuality>,
    speed: Option<&ModelSpeed>,
    provider: Option<&str>,
) -> Vec<ModelGroup> {
    let ms = |model: &str| {
        provider
            .and_then(|provider| get_model_speed(speed, provider, model))
            .unwrap_or(NO_MEASUREMENT)
    };
    let mut bands: [Vec<String>; 3] = Default::default();
    for model in models {
        let tier = quality
            .and_then(|quality| quality.get(*model))
            .copied()
            .unwrap_or(2);
        let index = usize::from(tier)
            .checked_sub(1)
            .filter(|index| *index < bands.len())
            .unwrap_or_else(|| panic!("the quality tier of {model} is {tier}, not 1, 2 or 3"));
        bands[index].push((*model).to_string());
    }
    const LABELS: [&str; 3] = ["Fastest", "Balanced", "Most capable"];
    bands
        .into_iter()
        .enumerate()
        .filter(|(_, models)| !models.is_empty())
        .map(|(index, mut models)| {
            // A stable sort: equal times keep the listed order.
            models.sort_by(|a, b| ms(a).partial_cmp(&ms(b)).unwrap_or(Ordering::Equal));
            ModelGroup {
                label: LABELS[index],
                models,
            }
        })
        .collect()
}

/// Whether at least one model of the provider has a measurement.
pub fn has_measurements(speed: Option<&ModelSpeed>, provider: &str, models: &[&str]) -> bool {
    models
        .iter()
        .any(|model| get_model_speed(speed, provider, model).is_some())
}

/// The fastest measured model of a provider. Pass `models` to ignore
/// measurements of models that are no longer listed: a retired model must
/// not make its provider look fast.
pub fn provider_speed(
    speed: Option<&ModelSpeed>,
    provider: &str,
    models: Option<&[&str]>,
) -> Option<f64> {
    let speed = speed?;
    let prefix = format!("{provider}:");
    let mut best: Option<f64> = None;
    for (key, ms) in speed {
        let Some(model) = key.strip_prefix(&prefix) else {
            continue;
        };
        if !ms.is_finite() {
            continue;
        }
        if models.is_some_and(|models| !models.contains(&model)) {
            continue;
        }
        if best.is_none_or(|current| *ms < current) {
            best = Some(*ms);
        }
    }
    best
}

/// The measurements recent enough to pick a model from.
///
/// `at` holds the time each `"provider:model"` was last measured. A
/// measurement without a time is not fresh: models die quietly, and a
/// provider that answers in someone else's place must not be sent to a model
/// that was only fast weeks ago. A measurement exactly `max_age_ms` old is
/// still trusted.
pub fn fresh_speed(
    speed: Option<&ModelSpeed>,
    at: Option<&ModelSpeedAt>,
    now: f64,
    max_age_ms: f64,
) -> ModelSpeed {
    let mut out = ModelSpeed::new();
    let (Some(speed), Some(at)) = (speed, at) else {
        return out;
    };
    for (key, ms) in speed {
        let Some(measured_at) = at.get(key).copied().filter(|at| at.is_finite()) else {
            continue;
        };
        if !ms.is_finite() || now - measured_at > max_age_ms {
            continue;
        }
        out.insert(key.clone(), *ms);
    }
    out
}

/// One measured model of one provider, with its quality tier.
#[derive(Debug, Clone, PartialEq)]
pub struct RankedModel {
    pub provider: String,
    pub model: String,
    pub ms: f64,
    /// 1 is lite, 2 standard, 3 flagship or router.
    pub tier: u8,
}

/// A provider whose models are ranked.
#[derive(Debug, Clone, Copy)]
pub struct RankableProvider<'a> {
    pub id: &'a str,
    pub models: &'a [&'a str],
    pub model_quality: Option<&'a ModelQuality>,
}

/// Every measured model of the given providers, fastest first. Equal times
/// keep the order the providers were given in.
pub fn rank_measured_models(
    providers: &[RankableProvider<'_>],
    speed: Option<&ModelSpeed>,
) -> Vec<RankedModel> {
    let mut out: Vec<RankedModel> = Vec::new();
    for provider in providers {
        for model in provider.models {
            if let Some(ms) = get_model_speed(speed, provider.id, model) {
                let tier = provider
                    .model_quality
                    .and_then(|quality| quality.get(*model))
                    .copied()
                    .unwrap_or(2);
                out.push(RankedModel {
                    provider: provider.id.to_string(),
                    model: (*model).to_string(),
                    ms,
                    tier,
                });
            }
        }
    }
    out.sort_by(|a, b| a.ms.partial_cmp(&b.ms).unwrap_or(Ordering::Equal));
    out
}

/// The fastest model across several providers, by the same rule as
/// [`pick_fastest_good`]: standard-quality models first, and only when none
/// of those was measured does a lite or flagship model count.
pub fn pick_fastest_overall(
    providers: &[RankableProvider<'_>],
    speed: Option<&ModelSpeed>,
) -> Option<RankedModel> {
    let ranked = rank_measured_models(providers, speed);
    ranked
        .iter()
        .find(|model| model.tier == 2)
        .or(ranked.first())
        .cloned()
}

/// The "fastest good" default: the fastest measured model among the
/// provider's standard-quality models.
///
/// A model that is not listed in `quality` is standard. The default must
/// not be a lite model (too weak for interview answers) and must not be a
/// router, so only tier 2 competes; if none of those has been measured, any
/// measured model is used. Equal times keep the first one listed.
pub fn pick_fastest_good(
    provider: &str,
    models: &[&str],
    speed: Option<&ModelSpeed>,
    quality: Option<&ModelQuality>,
) -> Option<String> {
    let measured: Vec<(&str, f64)> = models
        .iter()
        .filter_map(|model| get_model_speed(speed, provider, model).map(|ms| (*model, ms)))
        .collect();
    if measured.is_empty() {
        return None;
    }
    let standard: Vec<&(&str, f64)> = measured
        .iter()
        .filter(|(model, _)| {
            quality
                .and_then(|quality| quality.get(*model))
                .copied()
                .unwrap_or(2)
                == 2
        })
        .collect();
    let pool: Vec<&(&str, f64)> = if standard.is_empty() {
        measured.iter().collect()
    } else {
        standard
    };
    let mut best = pool[0];
    for candidate in &pool[1..] {
        if candidate.1 < best.1 {
            best = candidate;
        }
    }
    Some(best.0.to_string())
}

/// Measured models of a provider, fastest first. Unmeasured ones come last,
/// in their listed order.
pub fn ranked_models(
    provider: &str,
    models: &[&str],
    speed: Option<&ModelSpeed>,
) -> Vec<(String, Option<f64>)> {
    let mut out: Vec<(String, Option<f64>)> = models
        .iter()
        .map(|model| {
            (
                (*model).to_string(),
                get_model_speed(speed, provider, model),
            )
        })
        .collect();
    out.sort_by(|a, b| {
        a.1.unwrap_or(NO_MEASUREMENT)
            .partial_cmp(&b.1.unwrap_or(NO_MEASUREMENT))
            .unwrap_or(Ordering::Equal)
    });
    out
}

/// Identity of the key and model a failure belongs to.
pub fn failure_fingerprint(api_key: &str, model: &str) -> String {
    format!("{}\0{}", text::trim(api_key), model)
}

/// 401 and 403 (bad key, no access), 404 (model gone) and 410 (model
/// retired) are the failures that will still be failures ten minutes
/// from now.
pub fn is_sticky_status(status: Option<u16>) -> bool {
    matches!(status, Some(401 | 403 | 404 | 410))
}

/// The providers whose last failure will still be a failure ten minutes
/// from now, so the next answers do not pay the same doomed request first.
///
/// Quota (429) and server (5xx) errors are deliberately not remembered: they
/// are temporary. Nothing here is persisted; the map lives for the app
/// session and is keyed by a fingerprint of the key and model that failed,
/// so changing either one makes the provider eligible again at once.
#[derive(Debug, Clone, Default)]
pub struct Health {
    entries: BTreeMap<Provider, Entry>,
}

#[derive(Debug, Clone)]
struct Entry {
    until: f64,
    fingerprint: String,
}

impl Health {
    /// An empty memory.
    pub fn new() -> Health {
        Health::default()
    }

    /// Records that `name` failed with a status that will not fix itself.
    pub fn mark_unhealthy(&mut self, name: Provider, fingerprint: &str, now: f64) {
        self.entries.insert(
            name,
            Entry {
                until: now + UNHEALTHY_WINDOW_MS,
                fingerprint: fingerprint.to_string(),
            },
        );
    }

    /// Whether `name` should be tried last (or not at all) for this key and
    /// model. A failure with another key or model, or one that has expired,
    /// is forgotten on the way.
    pub fn is_unhealthy(&mut self, name: Provider, fingerprint: &str, now: f64) -> bool {
        let Some(entry) = self.entries.get(&name) else {
            return false;
        };
        if entry.fingerprint != fingerprint || now >= entry.until {
            self.entries.remove(&name);
            return false;
        }
        true
    }

    /// Forgets one provider, or all of them.
    pub fn clear(&mut self, name: Option<Provider>) {
        match name {
            Some(name) => {
                self.entries.remove(&name);
            }
            None => self.entries.clear(),
        }
    }

    /// How many providers are remembered.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether no provider is remembered.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

/// What a request is made of, as far as the order of providers is concerned.
#[derive(Debug, Clone, Copy)]
pub struct OrderRequest<'a> {
    /// The provider the user chose.
    pub primary: Provider,
    /// The model the user chose.
    pub model: &'a str,
    /// Whether a screenshot goes with the request.
    pub has_image: bool,
    /// The key of every provider the user has entered.
    pub keys: &'a ApiKeys,
    /// Whether another provider may answer when the chosen one cannot.
    pub enabled: bool,
    /// Measured first-token time per model, when any was measured.
    pub speed: Option<&'a ModelSpeed>,
    /// When each measurement was taken.
    pub speed_at: Option<&'a ModelSpeedAt>,
    /// The time the request is made.
    pub now: f64,
}

/// The model a provider answers with when it stands in for the chosen one:
/// its fastest recently measured standard-quality model, or its first listed
/// model when there is none. A request that carries a screenshot always
/// goes to the first listed model, the only one known to accept images.
pub fn stand_in_model(
    name: Provider,
    speed: Option<&ModelSpeed>,
    speed_at: Option<&ModelSpeedAt>,
    has_image: bool,
    now: f64,
) -> &'static str {
    let models = name.models();
    let first = models.first().map_or("", |model| model.id);
    if has_image || speed.is_none() {
        return first;
    }
    let fresh = fresh_speed(speed, speed_at, now, MEASUREMENT_MAX_AGE_MS);
    let quality: ModelQuality = models
        .iter()
        .map(|model| (model.id.to_string(), model.quality))
        .collect();
    let ids: Vec<&str> = models.iter().map(|model| model.id).collect();
    let picked = pick_fastest_good(name.name(), &ids, Some(&fresh), Some(&quality));
    picked
        .and_then(|id| models.iter().find(|model| model.id == id))
        .map_or(first, |model| model.id)
}

/// The model the chosen provider answers with: the user's chosen model when
/// the provider still lists it, its stand-in model when it does not. A saved
/// setting can name a model the catalog has since retired — the store's
/// migrations only know the dead IDs they name — and asking anyway would
/// fail every answer (and mark the provider unhealthy for ten minutes)
/// until the user happened to re-pick the model in settings. So the answer
/// path refuses to ask a provider for a model it no longer lists.
///
/// Mirrors `primaryModel` in `src/lib/ai/index.ts`.
pub fn primary_model(
    name: Provider,
    chosen: &str,
    speed: Option<&ModelSpeed>,
    speed_at: Option<&ModelSpeedAt>,
    has_image: bool,
    now: f64,
) -> &'static str {
    match name.models().iter().find(|model| model.id == chosen) {
        Some(model) => model.id,
        None => stand_in_model(name, speed, speed_at, has_image, now),
    }
}

/// The order providers are tried in for one request: the chosen provider
/// first, then — if auto-switch is on — every other configured provider,
/// with a screenshot-capable provider always ahead of a blind one and a
/// provider that recently failed with a sticky status moved to the back.
///
/// Among the stand-ins the measured first-token time decides the order; a
/// provider without a measurement goes after the measured ones and keeps
/// the default order. Speed never overrides health, vision or the user's
/// own choice of provider. Unhealthy providers go last rather than being
/// dropped: they remain a last resort when nothing else answers.
pub fn candidate_order(request: &OrderRequest<'_>, health: &mut Health) -> Vec<Provider> {
    let has_image = request.has_image;
    let stand_in = |name: Provider| {
        stand_in_model(
            name,
            request.speed,
            request.speed_at,
            has_image,
            request.now,
        )
    };
    let configured = |name: Provider| {
        request
            .keys
            .get(&name)
            .is_some_and(|key| !text::trim(key).is_empty())
    };

    let mut others: Vec<Provider> = FALLBACK_ORDER
        .into_iter()
        .filter(|name| *name != request.primary && configured(*name))
        .collect();
    if let Some(speed) = request.speed {
        let speed_of = |name: Provider| {
            let ids: Vec<&str> = name.models().iter().map(|model| model.id).collect();
            get_model_speed(Some(speed), name.name(), stand_in(name))
                .or_else(|| provider_speed(Some(speed), name.name(), Some(&ids)))
                .unwrap_or(NO_MEASUREMENT)
        };
        // A stable sort: equal (or missing) times keep the default order.
        others.sort_by(|a, b| {
            speed_of(*a)
                .partial_cmp(&speed_of(*b))
                .unwrap_or(Ordering::Equal)
        });
    }

    let mut candidates = vec![request.primary];
    if request.enabled {
        candidates.extend(others);
    } else if has_image && !request.primary.sees_images() {
        // The vision rescue: a screenshot is rerouted to a provider that can
        // actually see it, whatever the auto-switch setting says.
        candidates.extend(others.into_iter().filter(|name| name.sees_images()));
    }
    if has_image {
        // Every provider that can see the screenshot goes before every
        // provider that cannot. The chosen provider keeps its place at the
        // head of its own group.
        let (seeing, blind): (Vec<Provider>, Vec<Provider>) =
            candidates.into_iter().partition(|name| name.sees_images());
        candidates = seeing;
        candidates.extend(blind);
    }
    if candidates.len() > 1 {
        let fingerprint = |name: Provider| {
            let model = if name == request.primary {
                primary_model(
                    name,
                    request.model,
                    request.speed,
                    request.speed_at,
                    has_image,
                    request.now,
                )
            } else {
                stand_in(name)
            };
            let key = request.keys.get(&name).map_or("", String::as_str);
            failure_fingerprint(key, model)
        };
        let mut healthy = Vec::with_capacity(candidates.len());
        let mut sick = Vec::new();
        for name in candidates {
            if health.is_unhealthy(name, &fingerprint(name), request.now) {
                sick.push(name);
            } else {
                healthy.push(name);
            }
        }
        healthy.extend(sick);
        candidates = healthy;
    }
    candidates
}

/// Which provider and model a request was handed to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Attempt {
    pub provider: Provider,
    pub model: String,
    /// 0 for the chosen provider, 1 and up for each stand-in after it.
    pub attempt: usize,
}

/// Why a request moved to another provider.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FallbackReason {
    /// The chosen provider has no vision model, so a screenshot was
    /// rerouted to one that can see it, before any request was sent.
    Vision,
    /// The provider that was tried hit a 429.
    Quota,
    /// Any other failure: server error, bad key, model gone, network.
    Error,
}

impl FallbackReason {
    /// The name the reason is stored and sent under.
    pub fn name(self) -> &'static str {
        match self {
            FallbackReason::Vision => "vision",
            FallbackReason::Quota => "quota",
            FallbackReason::Error => "error",
        }
    }

    /// The reason with this name, if there is one.
    pub fn from_name(name: &str) -> Option<FallbackReason> {
        match name {
            "vision" => Some(FallbackReason::Vision),
            "quota" => Some(FallbackReason::Quota),
            "error" => Some(FallbackReason::Error),
            _ => None,
        }
    }
}

/// A switch from one provider to the next.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FallbackEvent {
    pub from: Provider,
    pub to: Provider,
    pub reason: FallbackReason,
    /// The failure that caused the switch; absent for a vision reroute.
    pub message: Option<String>,
    /// The HTTP status of the failure, 0 when nothing answered at all.
    pub status: Option<u16>,
}

/// A short, key-free description of a failure for the switch notice.
pub fn describe_failure(event: &FallbackEvent) -> String {
    // The provider's stored name with its first letter capitalised.
    let name = event.from.name();
    let mut label = String::with_capacity(name.len());
    let mut letters = name.chars();
    if let Some(first) = letters.next() {
        label.extend(first.to_uppercase());
    }
    label.push_str(letters.as_str());
    match event.reason {
        FallbackReason::Quota => format!("{label} hit a rate limit"),
        _ => match event.status {
            Some(0) => format!("{label} could not be reached"),
            Some(status) => {
                let base = format!("{label} error {status}");
                // 402 (out of credits), 403 (the key or its project is
                // refused) and 410 (the model has retired) are the failures
                // the user has to act on, and the provider's own words are
                // the only clue which act: Hugging Face's empty credit
                // balance, Google's free-tier refusal, NVIDIA's end-of-life
                // date. Show them; every other status stays short.
                if matches!(status, 402 | 403 | 410) {
                    if let Some(message) = &event.message {
                        if !message.is_empty() {
                            return format!("{base} — {}", one_line(message));
                        }
                    }
                }
                base
            }
            None => format!("{label} failed"),
        },
    }
}

/// A failure of one provider, as the user is told about it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failure {
    pub name: Provider,
    pub message: String,
    pub status: Option<u16>,
}

/// One failure on one line, short enough for a notice: runs of whitespace
/// become one space, and a line longer than 140 characters is cut.
pub fn one_line(text: &str) -> String {
    let flat = text::collapse_whitespace(text);
    let flat = text::trim(&flat);
    if text::utf16_len(flat) > 140 {
        format!("{}…", text::utf16_slice(flat, 0, 139))
    } else {
        flat.to_string()
    }
}

/// The message every provider failing leaves behind: the first failure —
/// the root cause the user needs to see — and the rest listed after it.
pub fn all_providers_failed(failures: &[Failure], only_one_configured: bool) -> String {
    let Some(first) = failures.first() else {
        // The TypeScript throws here; there is nothing to say.
        return String::new();
    };
    let mut lines = vec![first.message.clone()];
    let others: Vec<String> = failures[1..]
        .iter()
        .map(|failure| format!("{}: {}", failure.name.name(), one_line(&failure.message)))
        .collect();
    if !others.is_empty() {
        lines.push(format!("Also tried — {}", others.join(" · ")));
    }
    if only_one_configured {
        lines.push(
            "No other provider is configured — add a second API key in Settings to enable automatic fallback."
                .to_string(),
        );
    }
    lines.join("\n")
}

/// The provider and model a hedge request goes to: the next provider in the
/// order that can take the request — a screenshot is never hedged to a
/// provider that cannot see it — or the one the first request is using when
/// nothing else qualifies.
pub fn hedge_target(request: &OrderRequest<'_>, health: &mut Health) -> Attempt {
    let order = candidate_order(request, health);
    let can_take = |name: Provider| !request.has_image || name.sees_images();
    let name = order
        .iter()
        .skip(1)
        .copied()
        .find(|name| can_take(*name))
        .or(order.first().copied())
        .unwrap_or(request.primary);
    let model = if name == request.primary {
        request.model.to_string()
    } else {
        stand_in_model(
            name,
            request.speed,
            request.speed_at,
            request.has_image,
            request.now,
        )
        .to_string()
    };
    Attempt {
        provider: name,
        model,
        attempt: 1,
    }
}

/// The sign, integer mantissa and power of two of a finite number that is
/// not zero: `x = mantissa * 2^shift`.
fn parts(x: f64) -> (bool, u64, i32) {
    let bits = x.to_bits();
    let negative = bits >> 63 == 1;
    let exponent = ((bits >> 52) & 0x7ff) as i32;
    let fraction = bits & ((1u64 << 52) - 1);
    if exponent == 0 {
        (negative, fraction, -1074)
    } else {
        (negative, fraction | (1u64 << 52), exponent - 1075)
    }
}

/// `Math.round(x)` as a string: the nearest integer, a tie going up. `-0`
/// prints as `0`, as it does in a JavaScript template.
///
/// A magnitude of 2^127 or more is printed in full instead of in the
/// exponent form JavaScript uses from 1e21 on; a measurement never gets
/// near either.
fn round_to_integer(x: f64) -> String {
    if x == 0.0 {
        return "0".to_string();
    }
    let (negative, mantissa, shift) = parts(x);
    let magnitude: u128 = if shift >= 0 {
        if shift > 74 {
            return format!("{x}");
        }
        (mantissa as u128) << shift
    } else {
        let places = (-shift) as u32;
        if places > 64 {
            0
        } else {
            let half = 1u128 << (places - 1);
            let fraction = (mantissa as u128) & ((1u128 << places) - 1);
            let up = if negative {
                fraction > half
            } else {
                fraction >= half
            };
            ((mantissa as u128) >> places) + u128::from(up)
        }
    };
    if magnitude == 0 {
        "0".to_string()
    } else if negative {
        format!("-{magnitude}")
    } else {
        magnitude.to_string()
    }
}

/// `x.toFixed(1)`: one decimal, a tie going away from zero. `-0.04` gives
/// `"-0.0"`, as it does in JavaScript.
fn to_fixed_1(x: f64) -> String {
    if x == 0.0 {
        return if x.is_sign_negative() { "-0.0" } else { "0.0" }.to_string();
    }
    let (negative, mantissa, shift) = parts(x);
    let scaled = 10 * u128::from(mantissa);
    let tenths: u128 = if shift >= 0 {
        if shift > 68 {
            return format!("{x}");
        }
        scaled << shift
    } else {
        let places = (-shift) as u32;
        if places > 57 {
            0
        } else {
            let half = 1u128 << (places - 1);
            let fraction = scaled & ((1u128 << places) - 1);
            (scaled >> places) + u128::from(fraction >= half)
        }
    };
    format!(
        "{}{}.{}",
        if negative { "-" } else { "" },
        tenths / 10,
        tenths % 10
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all_keys() -> ApiKeys {
        Provider::ALL
            .into_iter()
            .map(|provider| (provider, format!("k-{}", provider.name())))
            .collect()
    }

    fn request<'a>(keys: &'a ApiKeys) -> OrderRequest<'a> {
        OrderRequest {
            primary: Provider::Groq,
            model: "openai/gpt-oss-20b",
            has_image: false,
            keys,
            enabled: true,
            speed: None,
            speed_at: None,
            now: 1_000_000.0,
        }
    }

    #[test]
    fn a_band_has_a_name_and_a_label() {
        for band in [
            SpeedBand::Fast,
            SpeedBand::Balanced,
            SpeedBand::Slow,
            SpeedBand::Unknown,
        ] {
            assert_eq!(SpeedBand::from_name(band.name()), Some(band));
            assert!(!band.label().is_empty());
        }
        assert_eq!(SpeedBand::from_name("quick"), None);
    }

    #[test]
    fn the_bands_meet_at_their_limits() {
        assert_eq!(speed_band(Some(799.9)), SpeedBand::Fast);
        assert_eq!(speed_band(Some(800.0)), SpeedBand::Balanced);
        assert_eq!(speed_band(Some(1600.0)), SpeedBand::Balanced);
        assert_eq!(speed_band(Some(1600.1)), SpeedBand::Slow);
        assert_eq!(speed_band(Some(f64::NAN)), SpeedBand::Unknown);
        assert_eq!(speed_band(None), SpeedBand::Unknown);
        assert_eq!(speed_label(Some(420.0)), "Fast · 420 ms");
        assert_eq!(speed_label(Some(2100.0)), "Slow · 2.1 s");
        assert_eq!(speed_label(None), "Not measured");
    }

    #[test]
    fn rounding_follows_javascript() {
        assert_eq!(round_to_integer(0.5), "1");
        assert_eq!(round_to_integer(2.5), "3");
        assert_eq!(round_to_integer(-0.5), "0");
        assert_eq!(round_to_integer(-2.5), "-2");
        assert_eq!(round_to_integer(-2.6), "-3");
        assert_eq!(round_to_integer(0.499_999_999_999_999_94), "0");
        assert_eq!(round_to_integer(-0.0), "0");
        assert_eq!(to_fixed_1(1.25), "1.3");
        assert_eq!(to_fixed_1(1.249_999_999), "1.2");
        assert_eq!(to_fixed_1(-1.25), "-1.3");
        assert_eq!(to_fixed_1(-0.04), "-0.0");
        assert_eq!(to_fixed_1(0.0), "0.0");
        assert_eq!(to_fixed_1(1_000_000.0), "1000000.0");
    }

    #[test]
    fn only_sticky_statuses_are_remembered() {
        for status in [401, 403, 404] {
            assert!(is_sticky_status(Some(status)));
        }
        for status in [0, 200, 400, 429, 500, 503] {
            assert!(!is_sticky_status(Some(status)));
        }
        assert!(!is_sticky_status(None));
    }

    #[test]
    fn a_failure_is_forgotten_when_the_key_or_model_changes() {
        let mut health = Health::new();
        let fingerprint = failure_fingerprint(" k ", "model");
        assert_eq!(fingerprint, "k\0model");
        assert!(!health.is_unhealthy(Provider::Groq, &fingerprint, 0.0));
        health.mark_unhealthy(Provider::Groq, &fingerprint, 0.0);
        assert!(health.is_unhealthy(Provider::Groq, &fingerprint, UNHEALTHY_WINDOW_MS - 1.0));
        // Another model: the old failure says nothing about the new pair.
        assert!(!health.is_unhealthy(Provider::Groq, "k\0other", 1.0));
        assert!(health.is_empty());
        health.mark_unhealthy(Provider::Groq, &fingerprint, 0.0);
        assert!(!health.is_unhealthy(Provider::Groq, &fingerprint, UNHEALTHY_WINDOW_MS));
        assert!(health.is_empty());
    }

    #[test]
    fn the_chosen_provider_answers_first_and_the_rest_follow_in_order() {
        let keys = all_keys();
        let mut health = Health::new();
        let order = candidate_order(&request(&keys), &mut health);
        assert_eq!(order[0], Provider::Groq);
        assert_eq!(order.len(), Provider::ALL.len());
        let rest: Vec<Provider> = FALLBACK_ORDER
            .into_iter()
            .filter(|name| *name != Provider::Groq)
            .collect();
        assert_eq!(&order[1..], rest.as_slice());
    }

    #[test]
    fn without_auto_switch_only_a_screenshot_is_rerouted() {
        let keys = all_keys();
        let mut health = Health::new();
        let mut plain = request(&keys);
        plain.enabled = false;
        assert_eq!(candidate_order(&plain, &mut health), [Provider::Groq]);
        let mut shot = plain;
        shot.has_image = true;
        let order = candidate_order(&shot, &mut health);
        // Groq cannot see: the providers that can go first, Groq goes last,
        // and NVIDIA — blind as well — is not tried at all.
        assert_eq!(
            order,
            [
                Provider::Gemini,
                Provider::OpenRouter,
                Provider::OpenAi,
                Provider::Anthropic,
                Provider::Grok,
                Provider::Groq,
            ]
        );
    }

    #[test]
    fn an_unhealthy_provider_goes_last_but_is_not_dropped() {
        let keys = all_keys();
        let mut health = Health::new();
        health.mark_unhealthy(
            Provider::Gemini,
            &failure_fingerprint("k-gemini", "gemini-3.6-flash"),
            1_000_000.0,
        );
        let order = candidate_order(&request(&keys), &mut health);
        assert_eq!(order[0], Provider::Groq);
        assert_eq!(order[order.len() - 1], Provider::Gemini);
        assert_eq!(order.len(), Provider::ALL.len());
    }

    #[test]
    fn a_stand_in_uses_the_fastest_measured_standard_model() {
        let mut speed = ModelSpeed::new();
        speed.insert("groq:openai/gpt-oss-120b".to_string(), 900.0);
        speed.insert("groq:openai/gpt-oss-20b".to_string(), 300.0);
        let mut at = ModelSpeedAt::new();
        at.insert("groq:openai/gpt-oss-120b".to_string(), 10.0);
        at.insert("groq:openai/gpt-oss-20b".to_string(), 10.0);
        assert_eq!(
            stand_in_model(Provider::Groq, Some(&speed), Some(&at), false, 20.0),
            "openai/gpt-oss-20b"
        );
        // A screenshot goes to the first listed model, whatever was measured.
        assert_eq!(
            stand_in_model(Provider::Groq, Some(&speed), Some(&at), true, 20.0),
            "openai/gpt-oss-120b"
        );
        // A measurement older than a week is not trusted.
        assert_eq!(
            stand_in_model(
                Provider::Groq,
                Some(&speed),
                Some(&at),
                false,
                10.0 + MEASUREMENT_MAX_AGE_MS + 1.0
            ),
            "openai/gpt-oss-120b"
        );
        assert_eq!(
            stand_in_model(Provider::Groq, None, None, false, 20.0),
            "openai/gpt-oss-120b"
        );
    }

    #[test]
    fn a_notice_says_why_the_provider_was_left() {
        let event = |reason, status| FallbackEvent {
            from: Provider::OpenAi,
            to: Provider::Gemini,
            reason,
            message: None,
            status,
        };
        assert_eq!(
            describe_failure(&event(FallbackReason::Quota, Some(429))),
            "Openai hit a rate limit"
        );
        assert_eq!(
            describe_failure(&event(FallbackReason::Error, Some(0))),
            "Openai could not be reached"
        );
        assert_eq!(
            describe_failure(&event(FallbackReason::Error, Some(500))),
            "Openai error 500"
        );
        assert_eq!(
            describe_failure(&event(FallbackReason::Error, None)),
            "Openai failed"
        );
        assert_eq!(
            describe_failure(&event(FallbackReason::Vision, None)),
            "Openai failed"
        );
    }

    #[test]
    fn the_last_error_lists_what_was_tried_after_it() {
        let failure = |name, message: &str, status| Failure {
            name,
            message: message.to_string(),
            status,
        };
        assert_eq!(
            all_providers_failed(&[failure(Provider::Groq, "first", Some(429))], true),
            "first\nNo other provider is configured — add a second API key in Settings to enable automatic fallback."
        );
        assert_eq!(
            all_providers_failed(
                &[
                    failure(Provider::Groq, "first", Some(429)),
                    failure(Provider::Gemini, "second\nline", Some(500)),
                ],
                false
            ),
            "first\nAlso tried — gemini: second line"
        );
        assert_eq!(all_providers_failed(&[], false), "");
        assert_eq!(
            one_line(&format!("{} tail", "x".repeat(139))),
            format!("{}…", "x".repeat(139))
        );
    }

    #[test]
    fn the_hedge_goes_to_the_next_provider_that_can_take_the_request() {
        let keys = all_keys();
        let mut health = Health::new();
        let target = hedge_target(&request(&keys), &mut health);
        assert_eq!(target.provider, Provider::Gemini);
        assert_eq!(target.model, "gemini-3.6-flash");
        assert_eq!(target.attempt, 1);

        // With a screenshot the next provider is one that can see it: Groq
        // follows Gemini in the order, but it cannot look at the image.
        let mut shot = request(&keys);
        shot.primary = Provider::Gemini;
        shot.model = "gemini-3.8-flash";
        shot.has_image = true;
        let target = hedge_target(&shot, &mut health);
        assert_eq!(target.provider, Provider::OpenRouter);
        assert_eq!(target.model, "openrouter/auto");
        // ... unless nothing else qualifies: then the first request is repeated.
        let mut alone = shot;
        alone.enabled = false;
        let target = hedge_target(&alone, &mut health);
        assert_eq!(target.provider, Provider::Gemini);
        assert_eq!(target.model, "gemini-3.8-flash");
    }

    #[test]
    fn a_retired_model_does_not_make_its_provider_look_fast() {
        let mut speed = ModelSpeed::new();
        speed.insert("gemini:gemini-2.5-flash".to_string(), 60.0);
        speed.insert("gemini:gemini-3.8-flash".to_string(), 400.0);
        assert_eq!(provider_speed(Some(&speed), "gemini", None), Some(60.0));
        assert_eq!(
            provider_speed(
                Some(&speed),
                "gemini",
                Some(&["gemini-3.6-flash", "gemini-3.8-flash"])
            ),
            Some(400.0)
        );
        assert_eq!(
            provider_speed(Some(&speed), "gemini", Some(&["gemini-3.6-flash"])),
            None
        );
        assert_eq!(provider_speed(None, "gemini", None), None);
    }

    #[test]
    fn the_fastest_good_model_prefers_standard_quality() {
        let models = ["lite", "standard", "flagship"];
        let quality: ModelQuality = [
            ("lite".to_string(), 1),
            ("standard".to_string(), 2),
            ("flagship".to_string(), 3),
        ]
        .into_iter()
        .collect();
        let speed: ModelSpeed = [
            ("p:lite".to_string(), 90.0),
            ("p:standard".to_string(), 600.0),
            ("p:flagship".to_string(), 300.0),
        ]
        .into_iter()
        .collect();
        assert_eq!(
            pick_fastest_good("p", &models, Some(&speed), Some(&quality)),
            Some("standard".to_string())
        );
        // With no standard model measured, any measured model counts.
        let mut only = speed.clone();
        only.remove("p:standard");
        assert_eq!(
            pick_fastest_good("p", &models, Some(&only), Some(&quality)),
            Some("lite".to_string())
        );
        assert_eq!(pick_fastest_good("p", &models, None, Some(&quality)), None);
    }
}
