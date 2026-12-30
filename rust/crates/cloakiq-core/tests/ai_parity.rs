//! The Rust AI rules against the TypeScript.
//!
//! `fixtures/ai-parity.jsonl` holds what `src/lib/ai/` produced for a fixed
//! set of requests, measurements and failures. `node scripts/gen-ai-fixture.mjs`
//! writes it; this test checks that the Rust code gives the same answers.

use std::collections::BTreeMap;

use cloakiq_core::ai::{
    self, ApiKeys, Failure, FallbackEvent, FallbackReason, Health, ModelQuality, OrderRequest,
    RankableProvider, RankedModel,
};
use cloakiq_core::catalog::Provider;
use cloakiq_core::json::{self, Value};

const FIXTURE: &str = include_str!("fixtures/ai-parity.jsonl");

/// The instant the fixture was written at: 3 December 2026, 10:30 UTC.
const NOW: f64 = 1_796_293_800_000.0;

/// The least of each kind of record the fixture must hold, so a truncated
/// file cannot pass.
const LEAST: &[(&str, usize)] = &[
    ("catalog", 7),
    ("order", 800),
    ("hedge", 800),
    ("standin", 150),
    ("band", 60),
    ("label", 60),
    ("group", 80),
    ("has", 70),
    ("ranked", 70),
    ("pick", 80),
    ("providerSpeed", 200),
    ("fresh", 15),
    ("rank", 60),
    ("pickOverall", 60),
    ("fingerprint", 5),
    ("sticky", 1),
    ("healthSeq", 8),
    ("describe", 180),
    ("allFailed", 6),
    ("oneLine", 10),
];

/// A number the fixture can hold: the three it cannot are written as text.
fn number(value: &Value) -> Option<f64> {
    match value {
        Value::Number(number) => Some(*number),
        Value::String(text) => match text.as_str() {
            "NaN" => Some(f64::NAN),
            "Infinity" => Some(f64::INFINITY),
            "-Infinity" => Some(f64::NEG_INFINITY),
            _ => None,
        },
        _ => None,
    }
}

/// A member that is a map of numbers, or `None` when it is missing or null.
/// Entries whose value is not a number are left out, which is what the
/// TypeScript does with them.
fn numbers(value: Option<&Value>) -> Option<BTreeMap<String, f64>> {
    let value = value.filter(|value| !value.is_null())?;
    let mut map = BTreeMap::new();
    for (key, entry) in value.as_object()? {
        if let Some(number) = number(entry) {
            map.insert(key.clone(), number);
        }
    }
    Some(map)
}

fn strings(value: &Value) -> Vec<&str> {
    value
        .as_array()
        .unwrap_or_default()
        .iter()
        .filter_map(Value::as_str)
        .collect()
}

fn provider(name: &str) -> Provider {
    Provider::from_name(name).unwrap_or_else(|| panic!("{name} is not a provider"))
}

fn quality(value: Option<&Value>) -> Option<ModelQuality> {
    let value = value.filter(|value| !value.is_null())?;
    let mut map = ModelQuality::new();
    for (key, entry) in value.as_object()? {
        let tier = entry.as_f64().unwrap_or(0.0);
        map.insert(key.clone(), tier as u8);
    }
    Some(map)
}

fn keys(value: &Value) -> ApiKeys {
    let mut map = ApiKeys::new();
    for (name, key) in value.as_object().unwrap_or_default() {
        if let (Some(provider), Some(key)) = (Provider::from_name(name), key.as_str()) {
            map.insert(provider, key.to_string());
        }
    }
    map
}

/// An HTTP status, or nothing when the fixture does not hold a whole one.
fn status(value: Option<&Value>) -> Option<u16> {
    let number = value.and_then(Value::as_f64)?;
    (number.fract() == 0.0 && (0.0..=65535.0).contains(&number)).then_some(number as u16)
}

fn provider_names(providers: &[Provider]) -> Vec<&'static str> {
    providers.iter().map(|provider| provider.name()).collect()
}

fn ranked(value: &Value) -> Option<RankedModel> {
    let model = RankedModel {
        provider: value.str_at("provider").to_string(),
        model: value.str_at("model").to_string(),
        ms: value.num_at("ms", 0.0),
        tier: value.num_at("tier", 0.0) as u8,
    };
    (!value.is_null()).then_some(model)
}

/// What the fixture recorded for one line, and what the Rust code gives.
struct Check {
    line: usize,
    kind: String,
    expected: String,
    got: String,
}

fn same<T: PartialEq + std::fmt::Debug>(
    line: usize,
    kind: &str,
    expected: T,
    got: T,
) -> Option<Check> {
    (expected != got).then(|| Check {
        line,
        kind: kind.to_string(),
        expected: format!("{expected:?}"),
        got: format!("{got:?}"),
    })
}

fn same_text(line: usize, kind: &str, expected: &str, got: &str) -> Option<Check> {
    (expected != got).then(|| Check {
        line,
        kind: kind.to_string(),
        expected: expected.to_string(),
        got: got.to_string(),
    })
}

fn check_record(line: usize, record: &Value) -> Option<Check> {
    let kind = record.str_at("k");
    match kind {
        "catalog" => {
            let provider = provider(record.str_at("p"));
            let models = provider.models();
            let expected = record.at("models").as_array().unwrap_or_default();
            if models.len() != expected.len() {
                return Some(Check {
                    line,
                    kind: kind.to_string(),
                    expected: format!("{} models", expected.len()),
                    got: format!("{} models", models.len()),
                });
            }
            for (model, want) in models.iter().zip(expected) {
                let got = (model.id, model.name, model.description, model.quality);
                let expected = (
                    want.str_at("id"),
                    want.str_at("name"),
                    want.str_at("desc"),
                    want.num_at("q", 0.0) as u8,
                );
                if let Some(check) = same(line, kind, expected, got) {
                    return Some(check);
                }
            }
            same(
                line,
                kind,
                record.bool_at("blind", false),
                !provider.sees_images(),
            )
            .or_else(|| same(line, kind, record.str_at("warm"), provider.warm_host()))
        }
        "order" | "hedge" => {
            let keys = keys(record.at("keys"));
            let speed = numbers(record.get("speed"));
            let at = numbers(record.get("at"));
            let request = OrderRequest {
                primary: provider(record.str_at("primary")),
                model: record.str_at("model"),
                has_image: record.bool_at("image", false),
                keys: &keys,
                enabled: record.bool_at("enabled", false),
                speed: speed.as_ref(),
                speed_at: at.as_ref(),
                now: NOW,
            };
            let mut health = Health::new();
            for mark in record.at("sick").as_array().unwrap_or_default() {
                health.mark_unhealthy(
                    provider(mark.str_at("p")),
                    &ai::failure_fingerprint(mark.str_at("key"), mark.str_at("model")),
                    mark.num_at("at", 0.0),
                );
            }
            if kind == "order" {
                let got = provider_names(&ai::candidate_order(&request, &mut health));
                same(line, kind, strings(record.at("out")), got)
            } else {
                let got = ai::hedge_target(&request, &mut health);
                let expected = (
                    record.at("out").str_at("provider"),
                    record.at("out").str_at("model"),
                );
                same(
                    line,
                    kind,
                    expected,
                    (got.provider.name(), got.model.as_str()),
                )
            }
        }
        "standin" => {
            let speed = numbers(record.get("speed"));
            let at = numbers(record.get("at"));
            let got = ai::stand_in_model(
                provider(record.str_at("p")),
                speed.as_ref(),
                at.as_ref(),
                record.bool_at("image", false),
                NOW,
            );
            same_text(line, kind, record.str_at("out"), got)
        }
        "band" => {
            let ms = record.get("ms").and_then(number);
            let band = ai::speed_band(ms);
            same_text(line, kind, record.str_at("band"), band.name())
                .or_else(|| same_text(line, kind, record.str_at("label"), band.label()))
        }
        "label" => {
            let ms = record.get("ms").and_then(number);
            same_text(line, kind, record.str_at("out"), &ai::speed_label(ms))
        }
        "group" => {
            let models = strings(record.at("models"));
            let quality = quality(record.get("quality"));
            let speed = numbers(record.get("speed"));
            let got = ai::group_models_by_tier(
                &models,
                quality.as_ref(),
                speed.as_ref(),
                record.get("p").and_then(Value::as_str),
            );
            let expected: Vec<(&str, Vec<&str>)> = record
                .at("out")
                .as_array()
                .unwrap_or_default()
                .iter()
                .map(|group| (group.str_at("label"), strings(group.at("models"))))
                .collect();
            let got: Vec<(&str, Vec<&str>)> = got
                .iter()
                .map(|group| {
                    (
                        group.label,
                        group.models.iter().map(String::as_str).collect(),
                    )
                })
                .collect();
            same(line, kind, expected, got)
        }
        "has" => {
            let models = strings(record.at("models"));
            let speed = numbers(record.get("speed"));
            let got = ai::has_measurements(speed.as_ref(), record.str_at("p"), &models);
            same(line, kind, record.at("out").as_bool(), Some(got))
        }
        "providerSpeed" => {
            let speed = numbers(record.get("speed"));
            let listed = record.at("models");
            let models = (!listed.is_null()).then(|| strings(listed));
            let got = ai::provider_speed(speed.as_ref(), record.str_at("p"), models.as_deref());
            same(line, kind, record.get("out").and_then(number), got)
        }
        "fresh" => {
            let speed = numbers(record.get("speed"));
            let at = numbers(record.get("at"));
            let max_age = record
                .get("maxAge")
                .and_then(number)
                .unwrap_or(ai::MEASUREMENT_MAX_AGE_MS);
            let got = ai::fresh_speed(
                speed.as_ref(),
                at.as_ref(),
                record.num_at("now", 0.0),
                max_age,
            );
            let expected = numbers(Some(record.at("out"))).unwrap_or_default();
            same(line, kind, expected, got)
        }
        "pick" => {
            let models = strings(record.at("models"));
            let quality = quality(record.get("quality"));
            let speed = numbers(record.get("speed"));
            let got = ai::pick_fastest_good(
                record.str_at("p"),
                &models,
                speed.as_ref(),
                quality.as_ref(),
            );
            same(
                line,
                kind,
                record.get("out").and_then(Value::as_str),
                got.as_deref(),
            )
        }
        "rank" | "pickOverall" => {
            let speed = numbers(record.get("speed"));
            let listed: Vec<Vec<&str>> = record
                .at("providers")
                .as_array()
                .unwrap_or_default()
                .iter()
                .map(|provider| strings(provider.at("models")))
                .collect();
            let qualities: Vec<Option<ModelQuality>> = record
                .at("providers")
                .as_array()
                .unwrap_or_default()
                .iter()
                .map(|provider| quality(provider.get("modelQuality")))
                .collect();
            let entries = record.at("providers").as_array().unwrap_or_default();
            let providers: Vec<RankableProvider<'_>> = entries
                .iter()
                .enumerate()
                .map(|(index, provider)| RankableProvider {
                    id: provider.str_at("id"),
                    models: &listed[index],
                    model_quality: qualities[index].as_ref(),
                })
                .collect();
            if kind == "rank" {
                let got = ai::rank_measured_models(&providers, speed.as_ref());
                let expected: Vec<Option<RankedModel>> = record
                    .at("out")
                    .as_array()
                    .unwrap_or_default()
                    .iter()
                    .map(ranked)
                    .collect();
                same(line, kind, expected, got.into_iter().map(Some).collect())
            } else {
                let got = ai::pick_fastest_overall(&providers, speed.as_ref());
                same(line, kind, ranked(record.at("out")), got)
            }
        }
        "ranked" => {
            let models = strings(record.at("models"));
            let speed = numbers(record.get("speed"));
            let got = ai::ranked_models(record.str_at("p"), &models, speed.as_ref());
            let expected: Vec<(&str, Option<f64>)> = record
                .at("out")
                .as_array()
                .unwrap_or_default()
                .iter()
                .map(|model| (model.str_at("model"), model.get("ms").and_then(number)))
                .collect();
            let got: Vec<(&str, Option<f64>)> = got
                .iter()
                .map(|(model, ms)| (model.as_str(), *ms))
                .collect();
            same(line, kind, expected, got)
        }
        "fingerprint" => {
            let got = ai::failure_fingerprint(record.str_at("key"), record.str_at("model"));
            same_text(line, kind, record.str_at("out"), &got)
        }
        "sticky" => {
            let statuses = record.at("statuses").as_array().unwrap_or_default();
            let expected: Vec<Option<bool>> = record
                .at("out")
                .as_array()
                .unwrap_or_default()
                .iter()
                .map(Value::as_bool)
                .collect();
            let got: Vec<Option<bool>> = statuses
                .iter()
                .map(|status| Some(ai::is_sticky_status(self::status(Some(status)))))
                .collect();
            same(line, kind, expected, got)
        }
        "healthSeq" => {
            let mut health = Health::new();
            let mut got = Vec::new();
            for step in record.at("steps").as_array().unwrap_or_default() {
                let fingerprint = step.str_at("fp");
                let now = step.num_at("now", 0.0);
                match step.str_at("op") {
                    "mark" => health.mark_unhealthy(provider(step.str_at("p")), fingerprint, now),
                    "is" => {
                        got.push(health.is_unhealthy(provider(step.str_at("p")), fingerprint, now))
                    }
                    "clear" => health.clear(Some(provider(step.str_at("p")))),
                    _ => health.clear(None),
                }
            }
            let expected: Vec<Option<bool>> = record
                .at("out")
                .as_array()
                .unwrap_or_default()
                .iter()
                .map(Value::as_bool)
                .collect();
            same(
                line,
                kind,
                expected,
                got.into_iter().map(Some).collect::<Vec<_>>(),
            )
        }
        "describe" => {
            let event = FallbackEvent {
                from: provider(record.str_at("from")),
                to: provider(record.str_at("to")),
                reason: FallbackReason::from_name(record.str_at("reason"))
                    .unwrap_or_else(|| panic!("line {line}: unknown reason")),
                message: record
                    .get("message")
                    .and_then(Value::as_str)
                    .map(str::to_string),
                status: status(record.get("status")),
            };
            same_text(
                line,
                kind,
                record.str_at("out"),
                &ai::describe_failure(&event),
            )
        }
        "allFailed" => {
            let failures: Vec<Failure> = record
                .at("failures")
                .as_array()
                .unwrap_or_default()
                .iter()
                .map(|failure| Failure {
                    name: provider(failure.str_at("name")),
                    message: failure.str_at("message").to_string(),
                    status: status(failure.get("status")),
                })
                .collect();
            let got = ai::all_providers_failed(&failures, record.bool_at("onlyOne", false));
            let expected = record.str_at("out");
            if expected.starts_with("threw: ") {
                // The TypeScript throws when there is no failure at all; the
                // Rust has nothing to say and says nothing.
                same_text(line, kind, "", &got)
            } else {
                same_text(line, kind, expected, &got)
            }
        }
        "oneLine" => {
            let got = ai::one_line(record.str_at("in"));
            same_text(line, kind, record.str_at("out"), &got)
        }
        other => panic!("line {line}: the fixture has a record of kind {other:?}"),
    }
}

#[test]
fn the_two_apps_choose_the_same_providers() {
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    let mut checks: Vec<Check> = Vec::new();
    let mut lines = 0;

    for (number, line) in FIXTURE.lines().enumerate() {
        if line.is_empty() {
            continue;
        }
        lines += 1;
        let line_number = number + 1;
        let record = json::parse(line).unwrap_or_else(|err| panic!("line {line_number}: {err}"));
        let kind = record.str_at("k").to_string();
        *counts.entry(kind.clone()).or_default() += 1;
        if let Some(check) = check_record(line_number, &record) {
            checks.push(check);
        }
    }

    let missing: Vec<String> = LEAST
        .iter()
        .filter(|(kind, least)| counts.get(*kind).copied().unwrap_or(0) < *least)
        .map(|(kind, least)| {
            format!(
                "{kind}: {} of at least {least}",
                counts.get(*kind).copied().unwrap_or(0)
            )
        })
        .collect();
    assert!(
        missing.is_empty(),
        "the fixture is short of records: {missing:?}"
    );

    assert!(
        checks.is_empty(),
        "{} of {lines} records differ ({} kinds). The first ones:\n{}",
        checks.len(),
        counts.len(),
        checks
            .iter()
            .take(25)
            .map(|check| format!(
                "line {} ({}):\n  expected: {}\n  got:      {}",
                check.line, check.kind, check.expected, check.got
            ))
            .collect::<Vec<_>>()
            .join("\n")
    );
}

#[test]
fn every_measurement_of_a_listed_model_is_read_back() {
    // The fixture's "spread" set measures every listed model of every
    // provider; a model missing from the Rust catalog would show up here.
    let mut seen = 0;
    for line in FIXTURE.lines() {
        let Ok(record) = json::parse(line) else {
            continue;
        };
        if record.str_at("k") != "rank" {
            continue;
        }
        let speed = numbers(record.get("speed"));
        let Some(speed) = speed else { continue };
        for (key, ms) in &speed {
            let Some((name, model)) = key.split_once(':') else {
                continue;
            };
            let Some(provider) = Provider::from_name(name) else {
                continue;
            };
            if provider.has_model(model) {
                seen += 1;
                assert_eq!(
                    ai::get_model_speed(Some(&speed), name, model),
                    Some(*ms).filter(|ms| ms.is_finite()),
                    "{key}"
                );
            }
        }
    }
    assert!(seen > 100, "only {seen} measurements were read back");
}
