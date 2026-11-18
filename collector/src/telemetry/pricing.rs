// SPDX-License-Identifier: Apache-2.0 OR MIT
// Copyright (c) 2026 MtAgentLens Project

//! Versioned price book + pure cost computation.
//!
//! The book is **data** (`prices/pricing.toml`), shaped after Langfuse's
//! `Model` / `Price` / `PricingTier` (MIT except `ee/`): per `usage_type`
//! prices, integer micro-units, `priority` + `conditions` tiers and a
//! `start_date` version so historical costs never drift. No Langfuse code is
//! copied; only the data shape is referenced.
//!
//! Hard rules (ADR-0026 / research §5.5):
//! * cost is `None` when the model, the required price, the provider basis or
//!   the usage is not witnessed — **never 0 as "unknown"**;
//! * a measured 0 token count is a measured zero cost, not unknown;
//! * cache/reasoning categories are subsets of input/output and are priced by
//!   their own `usage_type`; they are never summed into `input`;
//! * all amounts are integer micro-units of the book currency (no floats).

use serde::Deserialize;
use std::collections::BTreeMap;
use std::sync::OnceLock;

pub const PRICE_BOOK_SCHEMA: &str = "mtl-price-book/1";
/// The only label the telemetry API may attach to a computed amount. It is a
/// list-price estimate from a versioned data file, **not** a billed cost and
/// **not** proof of provider identity.
pub const COST_KIND_LIST_PRICE: &str = "list_price_estimate";
pub const EMBEDDED_PRICE_BOOK: &str = include_str!("../../../prices/pricing.toml");
/// Number of tokens the `amount_micros_per_million_tokens` amount covers.
pub const TOKENS_PER_PRICE_UNIT: u128 = 1_000_000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PriceBookError {
    InvalidToml(String),
    Invalid(String),
}

impl std::fmt::Display for PriceBookError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidToml(message) => {
                write!(formatter, "price book TOML is invalid: {message}")
            }
            Self::Invalid(message) => write!(formatter, "price book is invalid: {message}"),
        }
    }
}

impl std::error::Error for PriceBookError {}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UsageType {
    Input,
    Output,
    CacheRead,
    CacheWrite,
    Reasoning,
}

impl UsageType {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Input => "input",
            Self::Output => "output",
            Self::CacheRead => "cache_read",
            Self::CacheWrite => "cache_write",
            Self::Reasoning => "reasoning",
        }
    }
}

/// Witnessed usage counts. `None` = not witnessed; `Some(0)` = measured zero.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct UsageTokens {
    pub input: Option<u64>,
    pub output: Option<u64>,
    pub cache_read: Option<u64>,
    pub cache_write: Option<u64>,
    pub reasoning: Option<u64>,
}

impl UsageTokens {
    fn observed(&self) -> Vec<(UsageType, u64)> {
        let mut observed = Vec::new();
        for (usage_type, value) in [
            (UsageType::Input, self.input),
            (UsageType::Output, self.output),
            (UsageType::CacheRead, self.cache_read),
            (UsageType::CacheWrite, self.cache_write),
            (UsageType::Reasoning, self.reasoning),
        ] {
            if let Some(value) = value {
                observed.push((usage_type, value));
            }
        }
        observed
    }

    fn is_witnessed(&self) -> bool {
        self.observed().iter().any(|(_, value)| *value > 0) || !self.observed().is_empty()
    }
}

/// Where the priced model identity came from.
///
/// `Config`/`Import` are authority witnesses. `ListPrice` means: look the
/// price book up over a provider-*reported* model string (e.g. the model field
/// of an LLM response) to produce an explicitly labelled list-price estimate.
/// It makes no provider/identity claim and is never a billed cost. `Passive`
/// is a SNI/host guess and must never be priced.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PricingBasis {
    Config,
    Import,
    ListPrice,
    Passive,
}

impl PricingBasis {
    /// Authority witness suitable for provider-identity claims.
    pub fn is_authority(self) -> bool {
        matches!(self, Self::Config | Self::Import)
    }

    /// Basis that may be priced at all (`Passive` stays unpriced).
    pub fn is_priceable(self) -> bool {
        matches!(self, Self::Config | Self::Import | Self::ListPrice)
    }
}

/// Conditions under which a tier applies (e.g. batch). Unknown condition keys
/// never match: a tier must be explicitly witnessed.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PricingContext {
    pub batch: Option<bool>,
}

impl PricingContext {
    fn lookup(&self, key: &str) -> Option<&'static str> {
        match key {
            "batch" => self.batch.map(|batch| if batch { "true" } else { "false" }),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct PriceBook {
    pub schema_version: String,
    pub price_version: String,
    pub currency: String,
    #[serde(default)]
    pub models: Vec<ModelPricing>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ModelPricing {
    pub match_pattern: String,
    #[serde(default = "default_unit")]
    pub unit: String,
    #[serde(default)]
    pub prices: Vec<PriceTier>,
}

fn default_unit() -> String {
    "per_million_tokens".to_string()
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct PriceTier {
    pub usage_type: UsageType,
    pub amount_micros_per_million_tokens: i64,
    #[serde(default)]
    pub priority: i32,
    pub start_date: String,
    pub tier_name: String,
    #[serde(default)]
    pub conditions: BTreeMap<String, String>,
}

/// One priced contribution.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CostLine {
    pub usage_type: UsageType,
    pub tokens: u64,
    pub amount_micros: u64,
    pub tier_name: String,
    pub priority: i32,
    pub start_date: String,
    pub currency: String,
}

/// Complete cost estimate. `None` is returned instead of a partial/guessed cost.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CostEstimate {
    pub total_micros: u64,
    pub currency: String,
    pub price_version: String,
    pub matched_pattern: String,
    pub as_of: String,
    pub lines: Vec<CostLine>,
}

impl PriceBook {
    pub fn from_toml_str(text: &str) -> Result<Self, PriceBookError> {
        let book: PriceBook =
            toml::from_str(text).map_err(|error| PriceBookError::InvalidToml(error.to_string()))?;
        book.validate()?;
        Ok(book)
    }

    fn validate(&self) -> Result<(), PriceBookError> {
        if self.schema_version != PRICE_BOOK_SCHEMA {
            return Err(PriceBookError::Invalid(format!(
                "schema_version must be `{PRICE_BOOK_SCHEMA}`, got `{}`",
                self.schema_version
            )));
        }
        if self.price_version.is_empty() {
            return Err(PriceBookError::Invalid(
                "price_version must not be empty".to_string(),
            ));
        }
        if self.currency.is_empty() || self.currency.len() > 8 {
            return Err(PriceBookError::Invalid(format!(
                "currency `{}` is not a plausible ISO currency code",
                self.currency
            )));
        }
        if self.models.is_empty() {
            return Err(PriceBookError::Invalid(
                "price book must contain at least one model".to_string(),
            ));
        }
        for model in &self.models {
            if model.match_pattern.is_empty() {
                return Err(PriceBookError::Invalid(
                    "model match_pattern must not be empty".to_string(),
                ));
            }
            if model.unit != "per_million_tokens" {
                return Err(PriceBookError::Invalid(format!(
                    "model `{}` has unsupported unit `{}`",
                    model.match_pattern, model.unit
                )));
            }
            if model.prices.is_empty() {
                return Err(PriceBookError::Invalid(format!(
                    "model `{}` has no prices",
                    model.match_pattern
                )));
            }
            for tier in &model.prices {
                if tier.tier_name.is_empty() {
                    return Err(PriceBookError::Invalid(format!(
                        "model `{}` has a price with an empty tier_name",
                        model.match_pattern
                    )));
                }
                if tier.amount_micros_per_million_tokens < 0 {
                    return Err(PriceBookError::Invalid(format!(
                        "model `{}` tier `{}` has a negative amount",
                        model.match_pattern, tier.tier_name
                    )));
                }
                if !is_iso_date(&tier.start_date) {
                    return Err(PriceBookError::Invalid(format!(
                        "model `{}` tier `{}` has start_date `{}` (expected YYYY-MM-DD)",
                        model.match_pattern, tier.tier_name, tier.start_date
                    )));
                }
                for (condition, value) in &tier.conditions {
                    if condition.is_empty() || value.is_empty() {
                        return Err(PriceBookError::Invalid(format!(
                            "model `{}` tier `{}` has an empty condition",
                            model.match_pattern, tier.tier_name
                        )));
                    }
                    if condition != "batch" {
                        return Err(PriceBookError::Invalid(format!(
                            "model `{}` tier `{}` uses unsupported condition `{condition}`",
                            model.match_pattern, tier.tier_name
                        )));
                    }
                    if value != "true" && value != "false" {
                        return Err(PriceBookError::Invalid(format!(
                            "model `{}` tier `{}` condition `{condition}` must be true/false",
                            model.match_pattern, tier.tier_name
                        )));
                    }
                }
            }
        }
        Ok(())
    }

    /// Most specific model match (longest literal prefix/suffix/exact pattern).
    fn match_model(&self, model: &str) -> Option<&ModelPricing> {
        self.models
            .iter()
            .filter(|candidate| pattern_matches(&candidate.match_pattern, model))
            .max_by_key(|candidate| candidate.match_pattern.len())
    }

    /// Price one witnessed usage set. Returns `None` when any needed price,
    /// the model identity or a priceable basis is missing.
    pub fn estimate(
        &self,
        model: &str,
        basis: PricingBasis,
        usage: &UsageTokens,
        context: &PricingContext,
        as_of: &str,
    ) -> Option<CostEstimate> {
        if !basis.is_priceable() || !is_iso_date(as_of) || !usage.is_witnessed() {
            return None;
        }
        let matched = self.match_model(model)?;
        let mut lines = Vec::new();
        let mut total_micros: u64 = 0;
        for (usage_type, tokens) in usage.observed() {
            if tokens == 0 {
                // Measured zero: contributes a measured zero, needs no price.
                continue;
            }
            let tier = matched
                .prices
                .iter()
                .filter(|tier| tier.usage_type == usage_type)
                .filter(|tier| tier.start_date.as_str() <= as_of)
                .filter(|tier| conditions_match(&tier.conditions, context))
                // Highest priority wins; ties resolve to the latest start_date.
                .max_by(|left, right| {
                    left.priority
                        .cmp(&right.priority)
                        .then_with(|| left.start_date.cmp(&right.start_date))
                })?;
            let amount_micros = prorate_micros(tokens, tier.amount_micros_per_million_tokens)?;
            total_micros = total_micros.checked_add(amount_micros)?;
            lines.push(CostLine {
                usage_type,
                tokens,
                amount_micros,
                tier_name: tier.tier_name.clone(),
                priority: tier.priority,
                start_date: tier.start_date.clone(),
                currency: self.currency.clone(),
            });
        }
        Some(CostEstimate {
            total_micros,
            currency: self.currency.clone(),
            price_version: self.price_version.clone(),
            matched_pattern: matched.match_pattern.clone(),
            as_of: as_of.to_string(),
            lines,
        })
    }
}

fn conditions_match(conditions: &BTreeMap<String, String>, context: &PricingContext) -> bool {
    conditions
        .iter()
        .all(|(key, expected)| context.lookup(key) == Some(expected.as_str()))
}

/// `*` wildcard at the beginning/end of a pattern, exact otherwise.
pub fn pattern_matches(pattern: &str, model: &str) -> bool {
    match (pattern.strip_prefix('*'), pattern.strip_suffix('*')) {
        (Some(suffix), _) if !suffix.contains('*') => model.ends_with(suffix),
        (_, Some(prefix)) if !prefix.contains('*') => model.starts_with(prefix),
        (None, None) => pattern == model,
        _ => false,
    }
}

/// Round `tokens * amount / 1M` to the nearest micro-unit (half up).
pub fn prorate_micros(tokens: u64, amount_micros_per_million: i64) -> Option<u64> {
    if amount_micros_per_million < 0 {
        return None;
    }
    let numerator = u128::from(tokens)
        .checked_mul(u128::try_from(amount_micros_per_million).ok()?)?
        .checked_add(TOKENS_PER_PRICE_UNIT / 2)?;
    u64::try_from(numerator / TOKENS_PER_PRICE_UNIT).ok()
}

/// `YYYY-MM-DD` shape check; lexicographic order is chronological order.
pub fn is_iso_date(value: &str) -> bool {
    let bytes = value.as_bytes();
    if bytes.len() != 10 {
        return false;
    }
    let digits = |range: std::ops::Range<usize>| bytes[range].iter().all(u8::is_ascii_digit);
    bytes[4] == b'-' && bytes[7] == b'-' && digits(0..4) && digits(5..7) && digits(8..10) && {
        let month: u8 = value[5..7].parse().unwrap_or(0);
        let day: u8 = value[8..10].parse().unwrap_or(0);
        (1..=12).contains(&month) && (1..=31).contains(&day)
    }
}

/// Convert a capture timestamp into the UTC `YYYY-MM-DD` price-version key.
///
/// Pure integer civil-date conversion (no chrono dependency); the same input
/// always yields the same price version, which keeps historical estimates
/// reproducible.
pub fn iso_date_from_unix_ns(timestamp_ns: u64) -> String {
    let days = (timestamp_ns / 86_400_000_000_000) as i64;
    // Howard Hinnant's `civil_from_days` algorithm.
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let day_of_era = z - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let year = year_of_era + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_prime = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_prime + 2) / 5 + 1;
    let month = if month_prime < 10 {
        month_prime + 3
    } else {
        month_prime - 9
    };
    let year = if month <= 2 { year + 1 } else { year };
    format!("{year:04}-{month:02}-{day:02}")
}

/// Process-wide embedded book.
pub fn embedded_price_book() -> &'static PriceBook {
    static BOOK: OnceLock<PriceBook> = OnceLock::new();
    BOOK.get_or_init(|| {
        PriceBook::from_toml_str(EMBEDDED_PRICE_BOOK)
            .unwrap_or_else(|error| panic!("embedded price book is invalid: {error}"))
    })
}

/// List-price estimate against the embedded book over a provider-reported
/// model string. `None` (never 0) when the model, a needed price or the usage
/// is not witnessed.
pub fn list_price_estimate(model: &str, usage: &UsageTokens, as_of: &str) -> Option<CostEstimate> {
    embedded_price_book().estimate(
        model,
        PricingBasis::ListPrice,
        usage,
        &PricingContext::default(),
        as_of,
    )
}

/// Convenience: price against the embedded book.
pub fn estimate_cost(
    model: &str,
    basis: PricingBasis,
    usage: &UsageTokens,
    context: &PricingContext,
    as_of: &str,
) -> Option<CostEstimate> {
    embedded_price_book().estimate(model, basis, usage, context, as_of)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn usage(input: Option<u64>, output: Option<u64>) -> UsageTokens {
        UsageTokens {
            input,
            output,
            ..UsageTokens::default()
        }
    }

    #[test]
    fn embedded_book_parses_and_is_versioned() {
        let book = embedded_price_book();
        assert_eq!(book.schema_version, PRICE_BOOK_SCHEMA);
        assert_eq!(book.price_version, "2026-11-15");
        assert_eq!(book.currency, "USD");
        assert!(book.models.len() >= 4);
    }

    #[test]
    fn standard_tier_prices_input_and_output_separately() {
        let cost = estimate_cost(
            "gpt-6.1-sol",
            PricingBasis::Config,
            &usage(Some(1_000_000), Some(1_000_000)),
            &PricingContext::default(),
            "2026-06-01",
        )
        .expect("priced");
        assert_eq!(cost.total_micros, 12_500_000);
        assert_eq!(cost.currency, "USD");
        assert_eq!(cost.price_version, "2026-11-15");
        assert_eq!(cost.lines.len(), 2);
        assert_eq!(cost.lines[0].usage_type, UsageType::Input);
        assert_eq!(cost.lines[0].usage_type.as_str(), "input");
        assert_eq!(cost.lines[0].amount_micros, 2_500_000);
        assert_eq!(cost.lines[1].usage_type, UsageType::Output);
        assert_eq!(cost.lines[1].amount_micros, 10_000_000);
    }

    #[test]
    fn batch_condition_selects_the_higher_priority_tier() {
        let standard = estimate_cost(
            "claude-opus-5-5",
            PricingBasis::Import,
            &usage(Some(1_000_000), None),
            &PricingContext { batch: Some(false) },
            "2026-06-01",
        )
        .unwrap();
        assert_eq!(standard.total_micros, 15_000_000);
        assert_eq!(standard.lines[0].tier_name, "standard");

        let batch = estimate_cost(
            "claude-opus-5-5",
            PricingBasis::Config,
            &usage(Some(1_000_000), None),
            &PricingContext { batch: Some(true) },
            "2026-06-01",
        )
        .unwrap();
        assert_eq!(batch.total_micros, 7_500_000);
        assert_eq!(batch.lines[0].tier_name, "batch");
        assert_eq!(batch.lines[0].priority, 10);
    }

    #[test]
    fn start_date_versions_do_not_rewrite_history() {
        let old = estimate_cost(
            "claude-opus-5-5",
            PricingBasis::Config,
            &usage(Some(1_000_000), None),
            &PricingContext::default(),
            "2026-06-01",
        )
        .unwrap();
        assert_eq!(old.total_micros, 15_000_000);
        assert_eq!(old.lines[0].start_date, "2026-01-01");

        let future = estimate_cost(
            "claude-opus-5-5",
            PricingBasis::Config,
            &usage(Some(1_000_000), None),
            &PricingContext::default(),
            "2026-11-15",
        )
        .unwrap();
        assert_eq!(future.total_micros, 16_000_000);
        assert_eq!(future.lines[0].start_date, "2026-11-01");

        assert!(
            estimate_cost(
                "claude-opus-5-5",
                PricingBasis::Config,
                &usage(Some(1_000_000), None),
                &PricingContext::default(),
                "2025-12-31",
            )
            .is_none(),
            "no price version predates 2026-01-01"
        );
    }

    #[test]
    fn cache_read_has_its_own_subset_price() {
        let cost = estimate_cost(
            "claude-opus-5-5",
            PricingBasis::Config,
            &UsageTokens {
                input: Some(500_000),
                output: Some(0),
                cache_read: Some(1_000_000),
                ..UsageTokens::default()
            },
            &PricingContext::default(),
            "2026-06-01",
        )
        .unwrap();
        assert_eq!(cost.total_micros, 7_500_000 + 1_500_000);
        let cache_line = cost
            .lines
            .iter()
            .find(|line| line.usage_type == UsageType::CacheRead)
            .unwrap();
        assert_eq!(cache_line.amount_micros, 1_500_000);
    }

    #[test]
    fn unknown_model_passive_basis_and_missing_price_are_none() {
        let tokens = usage(Some(1_000), None);
        assert!(
            estimate_cost(
                "vendor-unknown-model-9",
                PricingBasis::Config,
                &tokens,
                &PricingContext::default(),
                "2026-06-01",
            )
            .is_none()
        );
        assert!(
            estimate_cost(
                "gpt-6.1-sol",
                PricingBasis::Passive,
                &tokens,
                &PricingContext::default(),
                "2026-06-01",
            )
            .is_none(),
            "passive SNI/host identity must never be priced"
        );
        assert!(
            estimate_cost(
                "gpt-6.1-sol",
                PricingBasis::Config,
                &UsageTokens::default(),
                &PricingContext::default(),
                "2026-06-01",
            )
            .is_none(),
            "no witnessed usage means unknown cost"
        );
        // gpt-6.1-sol has no cache_write price: a used cache_write => None.
        assert!(
            estimate_cost(
                "gpt-6.1-sol",
                PricingBasis::Config,
                &UsageTokens {
                    cache_write: Some(10),
                    ..UsageTokens::default()
                },
                &PricingContext::default(),
                "2026-06-01",
            )
            .is_none()
        );
    }

    #[test]
    fn wildcard_model_pattern_matches_only_as_fallback() {
        assert!(pattern_matches(
            "claude-haiku-4-5*",
            "claude-haiku-4-5-20260101"
        ));
        assert!(!pattern_matches("claude-haiku-4-5*", "claude-opus-5-5"));
        assert!(pattern_matches("*sol", "gpt-6.1-sol"));
        assert!(!pattern_matches("gpt", "gpt-6.1-sol"));
        let cost = estimate_cost(
            "claude-haiku-4-5-20260101",
            PricingBasis::Import,
            &usage(Some(1_000_000), None),
            &PricingContext::default(),
            "2026-06-01",
        )
        .unwrap();
        assert_eq!(cost.total_micros, 800_000);
        assert_eq!(cost.matched_pattern, "claude-haiku-4-5*");
    }

    #[test]
    fn integer_proration_rounds_half_up() {
        assert_eq!(prorate_micros(1_000_000, 15_000_000), Some(15_000_000));
        assert_eq!(prorate_micros(1, 15_000_000), Some(15));
        assert_eq!(prorate_micros(3, 2_500_000), Some(8)); // 7.5 -> 8
        assert_eq!(prorate_micros(0, 2_500_000), Some(0));
        assert_eq!(prorate_micros(10, -1), None);
    }

    #[test]
    fn list_price_basis_prices_reported_models_without_identity_claim() {
        let usage = usage(Some(1_000_000), Some(1_000_000));
        let list = list_price_estimate("gpt-6.1-sol", &usage, "2026-06-01").expect("priced");
        assert_eq!(list.total_micros, 12_500_000);
        assert_eq!(list.currency, "USD");
        // Config/import keep pricing; passive SNI/host guesses stay unknown.
        assert!(
            estimate_cost(
                "gpt-6.1-sol",
                PricingBasis::Passive,
                &usage,
                &PricingContext::default(),
                "2026-06-01",
            )
            .is_none()
        );
        assert!(
            estimate_cost(
                "gpt-6.1-sol",
                PricingBasis::Config,
                &usage,
                &PricingContext::default(),
                "2026-06-01",
            )
            .is_some()
        );
        assert_eq!(COST_KIND_LIST_PRICE, "list_price_estimate");
        assert!(!PricingBasis::ListPrice.is_authority());
        assert!(PricingBasis::ListPrice.is_priceable());
    }

    #[test]
    fn iso_date_from_unix_ns_is_deterministic_and_utc() {
        assert_eq!(iso_date_from_unix_ns(0), "1970-01-01");
        assert_eq!(
            iso_date_from_unix_ns(1_786_752_000_000_000_000),
            "2026-08-15"
        );
        assert_eq!(
            iso_date_from_unix_ns(1_794_700_800_000_000_000),
            "2026-11-15"
        );
        // Sub-day precision resolves to the same UTC date.
        assert_eq!(
            iso_date_from_unix_ns(1_794_700_800_000_000_000 + 86_399_999_999_999),
            "2026-11-15"
        );
        assert_eq!(
            iso_date_from_unix_ns(1_794_700_800_000_000_000 + 86_400_000_000_000),
            "2026-11-16"
        );
    }

    #[test]
    fn invalid_books_and_dates_are_rejected() {
        let wrong_schema = EMBEDDED_PRICE_BOOK.replace(
            "schema_version = \"mtl-price-book/1\"",
            "schema_version = \"mtl-price-book/999\"",
        );
        assert!(matches!(
            PriceBook::from_toml_str(&wrong_schema),
            Err(PriceBookError::Invalid(_))
        ));
        let bad_date = EMBEDDED_PRICE_BOOK
            .replace("start_date = \"2026-01-01\"", "start_date = \"2026-13-45\"");
        assert!(matches!(
            PriceBook::from_toml_str(&bad_date),
            Err(PriceBookError::Invalid(_))
        ));
        assert!(matches!(
            PriceBook::from_toml_str("not = [valid"),
            Err(PriceBookError::InvalidToml(_))
        ));
        assert!(!is_iso_date("2026-1-01"));
        assert!(is_iso_date("2026-01-01"));
        assert!(
            estimate_cost(
                "gpt-6.1-sol",
                PricingBasis::Config,
                &usage(Some(1), None),
                &PricingContext::default(),
                "not-a-date",
            )
            .is_none()
        );
    }
}
