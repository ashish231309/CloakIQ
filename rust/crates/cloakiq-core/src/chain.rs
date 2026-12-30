//! One answer, from the first provider that can give it.
//!
//! Ported from `streamWithFallback` in `src/lib/ai/index.ts`. The chosen
//! provider is asked first; when it cannot answer, the next provider the
//! user has a key for is asked, in the order [`crate::ai::candidate_order`]
//! decides. Two things are never retried elsewhere: a failure after text
//! has already been shown (starting over would duplicate it) and an answer
//! the user stopped.

use crate::ai::{
    self, ApiKeys, Attempt, Failure, FallbackEvent, FallbackReason, Health, ModelSpeed,
    ModelSpeedAt, OrderRequest,
};
use crate::catalog::Provider;
use crate::provider::{self, AnswerRequest, Cancel, Http, ProviderError};

/// What an answer is made of, as far as the chain is concerned.
#[derive(Debug, Clone)]
pub struct ChainRequest<'a> {
    /// The provider the user chose.
    pub primary: Provider,
    /// The question, the model and the screenshot.
    pub answer: &'a AnswerRequest,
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
    /// Raised when the user has stopped this answer, or when a hedge has
    /// picked another request over this one.
    pub cancel: Cancel,
}

/// Why the chain did not produce an answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChainError {
    /// Every provider that could be tried failed. The message is for the
    /// user: the first failure, then what was tried after it.
    AllFailed(String),
    /// The answer was stopped: text was already shown, or the user stopped
    /// it. Nothing else may answer in its place.
    Stopped(ProviderError),
}

/// Asks the chosen provider for an answer and, when it cannot give one,
/// the next configured provider.
///
/// `on_attempt` is called for every provider a request is handed to, before
/// it is sent; `on_fallback` for every switch, the moment the next provider
/// is chosen; `on_text` for every piece of the answer as it arrives.
/// Returning `false` from `on_text` stops the answer.
pub fn stream_with_fallback(
    http: &dyn Http,
    request: &ChainRequest<'_>,
    health: &mut Health,
    on_attempt: &mut dyn FnMut(&Attempt),
    on_fallback: &mut dyn FnMut(&FallbackEvent),
    on_text: &mut dyn FnMut(&str) -> bool,
) -> Result<(), ChainError> {
    let has_image = request.answer.has_image();
    let order_request = OrderRequest {
        primary: request.primary,
        model: &request.answer.model,
        has_image,
        keys: request.keys,
        enabled: request.enabled,
        speed: request.speed,
        speed_at: request.speed_at,
        now: request.now,
    };
    let candidates = ai::candidate_order(&order_request, health);
    let configured_count = candidates.len();

    // A screenshot the chosen provider cannot see is rerouted before any
    // request goes out.
    if has_image && !request.primary.sees_images() && candidates.first() != Some(&request.primary) {
        if let Some(first) = candidates.first() {
            on_fallback(&FallbackEvent {
                from: request.primary,
                to: *first,
                reason: FallbackReason::Vision,
                message: None,
                status: None,
            });
        }
    }

    let mut failures: Vec<Failure> = Vec::new();
    for (index, name) in candidates.iter().copied().enumerate() {
        // The chosen provider keeps the user's model (see
        // `ai::primary_model` for the one case it does not: a model the
        // catalog no longer lists); anyone standing in for it answers with
        // its own. Checked by name, not by position: a rerouted screenshot
        // can put the chosen provider further back.
        let model = if name == request.primary {
            ai::primary_model(
                name,
                &request.answer.model,
                request.speed,
                request.speed_at,
                has_image,
                request.now,
            )
            .to_string()
        } else {
            ai::stand_in_model(
                name,
                request.speed,
                request.speed_at,
                has_image,
                request.now,
            )
            .to_string()
        };
        let mut answer = request.answer.clone();
        answer.model = model.clone();
        answer.api_key = request.keys.get(&name).cloned();
        let mut yielded_any = false;
        on_attempt(&Attempt {
            provider: name,
            model: model.clone(),
            attempt: index,
        });
        let result = provider::stream_answer(name, http, &answer, &request.cancel, &mut |text| {
            yielded_any = true;
            on_text(text)
        });
        let error = match result {
            Ok(()) => return Ok(()),
            Err(error) => error,
        };
        // Text is already on screen: starting elsewhere would duplicate it.
        // The user stopped this answer (Stop, a new question, a tab change),
        // or a hedge picked another request: nothing else answers in its
        // place.
        if yielded_any || request.cancel.is_cancelled() {
            return Err(ChainError::Stopped(error));
        }

        let status = error.status;
        failures.push(Failure {
            name,
            message: error.message.clone(),
            status,
        });
        if ai::is_sticky_status(status) {
            let key = request.keys.get(&name).map_or("", String::as_str);
            health.mark_unhealthy(name, &ai::failure_fingerprint(key, &model), request.now);
        }

        let Some(next) = candidates.get(index + 1) else {
            return Err(ChainError::AllFailed(ai::all_providers_failed(
                &failures,
                configured_count == 1,
            )));
        };
        on_fallback(&FallbackEvent {
            from: name,
            to: *next,
            reason: if status == Some(429) {
                FallbackReason::Quota
            } else {
                FallbackReason::Error
            },
            message: Some(error.message),
            status,
        });
    }
    // The order always holds the chosen provider, so the loop always
    // returns; this is here for the type.
    Err(ChainError::AllFailed(String::new()))
}
