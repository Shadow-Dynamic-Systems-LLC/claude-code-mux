use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::time::{Duration, Instant};

/// Provider cost configuration with pricing and limits
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProviderCostConfig {
    pub provider: String,
    pub model: String,

    /// Pricing per 1M tokens
    pub cost_per_1m_input: f64,
    pub cost_per_1m_output: f64,

    /// Subscription/quota info
    pub pricing_model: PricingModel,
    pub reset_period: ResetPeriod,

    /// Limits
    pub max_context_tokens: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hard_cap_tokens: Option<u64>, // For subscription buckets
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rpm_limit: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tpm_limit: Option<u64>,

    /// Quality metadata
    pub latency_class: LatencyClass,
    pub trust_level: ProviderTrust,

    /// Additional constraints
    #[serde(default)]
    pub requires_thinking: Option<bool>, // Some providers don't support thinking

    /// Capability metadata
    #[serde(default)]
    pub capabilities: Vec<String>,
}

/// Pricing model for a provider
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum PricingModel {
    PayAsYouGo,
    Subscription { monthly_price: f64 },
    Hybrid { base_price: f64, overage_rate: f64 },
}

/// How often quotas reset
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub enum ResetPeriod {
    FiveHour,
    Daily,
    Weekly,
    Monthly,
}

impl ResetPeriod {
    pub fn as_duration(&self) -> Duration {
        match self {
            ResetPeriod::FiveHour => Duration::from_secs(5 * 3600),
            ResetPeriod::Daily => Duration::from_secs(24 * 3600),
            ResetPeriod::Weekly => Duration::from_secs(7 * 24 * 3600),
            ResetPeriod::Monthly => Duration::from_secs(30 * 24 * 3600), // Approximate
        }
    }
}

/// Expected latency class
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub enum LatencyClass {
    Fast,   // < 1s to first token
    Medium, // 1-3s
    Slow,   // > 3s
}

/// Trust level for security decisions
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum ProviderTrust {
    NonSensitiveOnly, // Untrusted, avoid sensitive data
    Restricted,       // Trusted third-party
    Full,             // First-party, self-hosted
}

/// Tracks usage across reset periods
pub struct UsageTracker {
    buckets: HashMap<String, BucketUsage>,
}

#[derive(Debug, Clone)]
struct BucketUsage {
    current_tokens: u64,
    current_requests: u32,
    window_start: Instant,
    config: ProviderCostConfig,
}

impl UsageTracker {
    pub fn new() -> Self {
        Self {
            buckets: HashMap::new(),
        }
    }

    /// Register a provider cost configuration
    pub fn register_provider(&mut self, config: ProviderCostConfig) {
        let key = format!("{}:{}", config.provider, config.model);
        self.buckets.insert(
            key,
            BucketUsage {
                current_tokens: 0,
                current_requests: 0,
                window_start: Instant::now(),
                config,
            },
        );
    }

    /// Record usage for a provider
    pub fn record_usage(&mut self, provider: &str, model: &str, tokens: u64) {
        let key = format!("{}:{}", provider, model);
        if let Some(bucket) = self.buckets.get_mut(&key) {
            // Check if we need to reset the window
            bucket.check_and_reset();

            bucket.current_tokens += tokens;
            bucket.current_requests += 1;
        }
    }

    /// Calculate effective cost with depletion penalty
    pub fn effective_cost(
        &self,
        provider: &str,
        model: &str,
        input_tokens: usize,
        output_tokens: usize,
    ) -> f64 {
        let key = format!("{}:{}", provider, model);
        let bucket = match self.buckets.get(&key) {
            Some(b) => b,
            None => return f64::MAX, // Unknown provider = infinite cost
        };

        // Base cost per 1M tokens
        let base_cost = (input_tokens as f64 / 1_000_000.0) * bucket.config.cost_per_1m_input
            + (output_tokens as f64 / 1_000_000.0) * bucket.config.cost_per_1m_output;

        // Apply depletion penalty for subscription buckets
        if let Some(hard_cap) = bucket.config.hard_cap_tokens {
            let usage_fraction = bucket.current_tokens as f64 / hard_cap as f64;
            let penalty = 1.0 / (1.0 - usage_fraction + 0.01); // ε = 0.01
            return base_cost * penalty;
        }

        base_cost
    }

    /// Check if provider has capacity for request
    pub fn is_available(&self, provider: &str, model: &str, tokens: usize) -> bool {
        let key = format!("{}:{}", provider, model);
        let bucket = match self.buckets.get(&key) {
            Some(b) => b,
            None => return false,
        };

        // Check hard cap
        if let Some(hard_cap) = bucket.config.hard_cap_tokens {
            if bucket.current_tokens + tokens as u64 > hard_cap {
                return false;
            }
        }

        // Check TPM limit (tokens per minute)
        if let Some(tpm) = bucket.config.tpm_limit {
            // Simplified: just check if adding tokens would exceed limit
            if bucket.current_tokens + tokens as u64 > tpm {
                return false;
            }
        }

        true
    }

    /// Get all registered providers
    #[allow(dead_code)]
    pub fn list_providers(&self) -> Vec<(String, String)> {
        self.buckets
            .values()
            .map(|b| (b.config.provider.clone(), b.config.model.clone()))
            .collect()
    }

    /// Get usage stats for a provider
    #[allow(dead_code)]
    pub fn get_usage(&self, provider: &str, model: &str) -> Option<(u64, u32, f64)> {
        let key = format!("{}:{}", provider, model);
        self.buckets.get(&key).map(|b| {
            let usage_fraction = b
                .config
                .hard_cap_tokens
                .map(|cap| b.current_tokens as f64 / cap as f64)
                .unwrap_or(0.0);
            (b.current_tokens, b.current_requests, usage_fraction)
        })
    }
}

impl BucketUsage {
    fn check_and_reset(&mut self) {
        let elapsed = self.window_start.elapsed();
        let should_reset = elapsed >= self.config.reset_period.as_duration();

        if should_reset {
            self.current_tokens = 0;
            self.current_requests = 0;
            self.window_start = Instant::now();
        }
    }
}

impl Default for UsageTracker {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_test_config() -> ProviderCostConfig {
        ProviderCostConfig {
            provider: "test_provider".to_string(),
            model: "test_model".to_string(),
            cost_per_1m_input: 1.0,
            cost_per_1m_output: 2.0,
            pricing_model: PricingModel::Subscription {
                monthly_price: 20.0,
            },
            reset_period: ResetPeriod::Daily,
            max_context_tokens: 100000,
            hard_cap_tokens: Some(10_000_000),
            rpm_limit: None,
            tpm_limit: None,
            latency_class: LatencyClass::Medium,
            trust_level: ProviderTrust::Full,
            requires_thinking: None,
            capabilities: vec![],
        }
    }

    #[test]
    fn test_usage_tracking() {
        let mut tracker = UsageTracker::new();
        let config = make_test_config();
        tracker.register_provider(config);

        // Record usage
        tracker.record_usage("test_provider", "test_model", 1000);

        // Check usage
        let (tokens, requests, fraction) = tracker
            .get_usage("test_provider", "test_model")
            .expect("Provider should exist");
        assert_eq!(tokens, 1000);
        assert_eq!(requests, 1);
        assert!(fraction > 0.0 && fraction < 0.01);
    }

    #[test]
    fn test_effective_cost_with_depletion() {
        let mut tracker = UsageTracker::new();
        let config = make_test_config();
        tracker.register_provider(config);

        // Base cost with no usage
        let base_cost = tracker.effective_cost("test_provider", "test_model", 10000, 5000);
        assert!((base_cost - 0.02).abs() < 0.001); // (10k/1M * 1.0) + (5k/1M * 2.0)

        // Record 90% usage
        tracker.record_usage("test_provider", "test_model", 9_000_000);

        // Cost should be higher due to depletion penalty
        let depleted_cost = tracker.effective_cost("test_provider", "test_model", 10000, 5000);
        assert!(depleted_cost > base_cost * 5.0); // Should have significant penalty
    }

    #[test]
    fn test_availability_check() {
        let mut tracker = UsageTracker::new();
        let config = make_test_config();
        tracker.register_provider(config);

        // Should be available initially
        assert!(tracker.is_available("test_provider", "test_model", 1000));

        // Record usage near cap
        tracker.record_usage("test_provider", "test_model", 9_999_000);

        // Should not be available for large request
        assert!(!tracker.is_available("test_provider", "test_model", 2000));

        // Should still be available for small request
        assert!(tracker.is_available("test_provider", "test_model", 500));
    }
}
