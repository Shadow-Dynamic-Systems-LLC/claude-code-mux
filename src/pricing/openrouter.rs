use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, SystemTime};
use tokio::sync::RwLock;

const OPENROUTER_MODELS_API: &str = "https://openrouter.ai/api/v1/models";
const CACHE_FILE: &str = "openrouter-pricing.json";
const CACHE_DURATION_HOURS: u64 = 24;

/// OpenRouter model pricing information
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OpenRouterModel {
    pub id: String,
    pub name: String,
    pub pricing: ModelPricing,
    pub context_length: u32,
    pub architecture: Option<Architecture>,
    pub top_provider: Option<TopProvider>,
    pub per_request_limits: Option<PerRequestLimits>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModelPricing {
    pub prompt: String,  // Cost per token as string (e.g., "0.000001")
    pub completion: String,
    pub request: Option<String>,
    pub image: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Architecture {
    pub modality: String,
    pub tokenizer: String,
    pub instruct_type: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TopProvider {
    pub max_completion_tokens: Option<u32>,
    pub is_moderated: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PerRequestLimits {
    pub prompt_tokens: Option<String>,
    pub completion_tokens: Option<String>,
}

#[derive(Debug, Serialize, Deserialize)]
struct OpenRouterResponse {
    data: Vec<OpenRouterModel>,
}

/// OpenRouter pricing cache manager with in-memory lookup index.
///
/// The `models` field is populated after a successful `get_pricing()` call
/// (typically in a background task at startup). Handlers can then call
/// `calculate_cost()` for zero-allocation cost lookups.
#[derive(Clone)]
pub struct PricingCache {
    cache_path: PathBuf,
    /// model-id → (cost_per_input_token, cost_per_output_token)
    models: Arc<RwLock<HashMap<String, (f64, f64)>>>,
}

impl PricingCache {
    /// Create new pricing cache with default path
    pub fn new() -> Self {
        Self {
            cache_path: PathBuf::from(CACHE_FILE),
            models: Arc::new(RwLock::new(HashMap::new())),
        }
    }

    /// Create pricing cache with custom path
    #[allow(dead_code)]
    pub fn with_path(path: PathBuf) -> Self {
        Self {
            cache_path: path,
            models: Arc::new(RwLock::new(HashMap::new())),
        }
    }

    /// Check if cache file exists and is fresh (< 24 hours old)
    fn is_cache_fresh(&self) -> bool {
        if !self.cache_path.exists() {
            return false;
        }

        if let Ok(metadata) = std::fs::metadata(&self.cache_path) {
            if let Ok(modified) = metadata.modified() {
                if let Ok(elapsed) = SystemTime::now().duration_since(modified) {
                    return elapsed < Duration::from_secs(CACHE_DURATION_HOURS * 3600);
                }
            }
        }

        false
    }

    /// Load pricing data from cache file
    fn load_from_cache(&self) -> Result<Vec<OpenRouterModel>> {
        let content = std::fs::read_to_string(&self.cache_path)
            .context("Failed to read pricing cache file")?;

        let models: Vec<OpenRouterModel> = serde_json::from_str(&content)
            .context("Failed to parse pricing cache JSON")?;

        Ok(models)
    }

    /// Fetch fresh pricing data from OpenRouter API
    async fn fetch_from_api(&self) -> Result<Vec<OpenRouterModel>> {
        tracing::info!("📊 Fetching pricing data from OpenRouter API...");

        let client = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(30))
            .build()
            .context("Failed to build HTTP client")?;
        let response = client
            .get(OPENROUTER_MODELS_API)
            .header("User-Agent", format!("claude-code-mux/{}", env!("CARGO_PKG_VERSION")))
            .send()
            .await
            .context("Failed to fetch OpenRouter models API")?;

        if !response.status().is_success() {
            anyhow::bail!("OpenRouter API returned status: {}", response.status());
        }

        let api_response: OpenRouterResponse = response
            .json()
            .await
            .context("Failed to parse OpenRouter API response")?;

        tracing::info!("✅ Fetched {} models from OpenRouter", api_response.data.len());

        Ok(api_response.data)
    }

    /// Save pricing data to cache file
    fn save_to_cache(&self, models: &[OpenRouterModel]) -> Result<()> {
        let json = serde_json::to_string_pretty(models)
            .context("Failed to serialize pricing data")?;

        std::fs::write(&self.cache_path, json)
            .context("Failed to write pricing cache file")?;

        tracing::info!("💾 Saved pricing data to {}", self.cache_path.display());

        Ok(())
    }

    /// Get pricing data, using cache if fresh or fetching from API if stale.
    /// Also populates the in-memory lookup index for `calculate_cost()`.
    pub async fn get_pricing(&self) -> Result<Vec<OpenRouterModel>> {
        let models = if self.is_cache_fresh() {
            tracing::info!(
                "📦 Loading pricing from cache ({})",
                self.cache_path.display()
            );
            match self.load_from_cache() {
                Ok(models) => models,
                Err(e) => {
                    tracing::warn!("⚠️  Failed to load cache, fetching fresh data: {}", e);
                    let fetched = self.fetch_from_api().await?;
                    if let Err(e) = self.save_to_cache(&fetched) {
                        tracing::warn!("⚠️  Failed to save pricing cache: {}", e);
                    }
                    fetched
                }
            }
        } else {
            tracing::info!("🔄 Pricing cache is stale or missing, fetching fresh data");
            let fetched = self.fetch_from_api().await?;
            if let Err(e) = self.save_to_cache(&fetched) {
                tracing::warn!("⚠️  Failed to save pricing cache: {}", e);
            }
            fetched
        };

        // Populate the in-memory index
        self.populate_index(&models).await;

        Ok(models)
    }

    /// Force refresh pricing data from API
    #[allow(dead_code)]
    pub async fn refresh(&self) -> Result<Vec<OpenRouterModel>> {
        tracing::info!("🔄 Force refreshing pricing data from OpenRouter API");
        let models = self.fetch_from_api().await?;
        self.save_to_cache(&models)?;
        self.populate_index(&models).await;
        Ok(models)
    }

    /// Build the in-memory model-id → (input_cost, output_cost) index.
    async fn populate_index(&self, models: &[OpenRouterModel]) {
        let mut index = self.models.write().await;
        index.clear();
        for model in models {
            let input_cost = model.pricing.prompt.parse::<f64>().unwrap_or(0.0);
            let output_cost = model.pricing.completion.parse::<f64>().unwrap_or(0.0);
            index.insert(model.id.clone(), (input_cost, output_cost));
        }
        tracing::info!("💰 Indexed pricing for {} models", index.len());
    }

    /// Calculate the dollar cost for a request given the actual model id.
    ///
    /// Returns `None` if the model isn't in the pricing index (e.g. pricing
    /// data hasn't been fetched yet, or the model is unknown).
    pub async fn calculate_cost(
        &self,
        model_id: &str,
        input_tokens: u32,
        output_tokens: u32,
    ) -> Option<f64> {
        let index = self.models.read().await;
        let (input_cost_per_token, output_cost_per_token) = index.get(model_id)?;
        Some(
            input_cost_per_token * input_tokens as f64
                + output_cost_per_token * output_tokens as f64,
        )
    }

    /// Returns the number of models currently in the pricing index.
    #[allow(dead_code)]
    pub async fn model_count(&self) -> usize {
        self.models.read().await.len()
    }

    /// Convert pricing string to cost per million tokens
    #[allow(dead_code)]
    pub fn parse_pricing(price_str: &str) -> Result<f64> {
        let price: f64 = price_str
            .parse()
            .context("Failed to parse pricing value")?;

        // Convert from per-token to per-million-tokens
        Ok(price * 1_000_000.0)
    }
}

impl Default for PricingCache {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_test_models() -> Vec<OpenRouterModel> {
        vec![
            OpenRouterModel {
                id: "anthropic/claude-3.5-sonnet".to_string(),
                name: "Claude 3.5 Sonnet".to_string(),
                pricing: ModelPricing {
                    prompt: "0.000003".to_string(),     // $3 per 1M input tokens
                    completion: "0.000015".to_string(),  // $15 per 1M output tokens
                    request: None,
                    image: None,
                },
                context_length: 200_000,
                architecture: None,
                top_provider: None,
                per_request_limits: None,
            },
            OpenRouterModel {
                id: "openai/gpt-4o".to_string(),
                name: "GPT-4o".to_string(),
                pricing: ModelPricing {
                    prompt: "0.0000025".to_string(),
                    completion: "0.00001".to_string(),
                    request: None,
                    image: None,
                },
                context_length: 128_000,
                architecture: None,
                top_provider: None,
                per_request_limits: None,
            },
        ]
    }

    #[tokio::test]
    async fn test_populate_and_lookup() {
        let cache = PricingCache::new();
        assert_eq!(cache.model_count().await, 0);

        cache.populate_index(&make_test_models()).await;
        assert_eq!(cache.model_count().await, 2);

        // Known model
        let cost = cache
            .calculate_cost("anthropic/claude-3.5-sonnet", 1_000_000, 100_000)
            .await;
        // input:  1_000_000 * 0.000003 = $3.00
        // output:   100_000 * 0.000015 = $1.50
        // total: $4.50
        let cost = cost.expect("should find model");
        assert!((cost - 4.50).abs() < 0.001, "expected ~$4.50, got {}", cost);

        // Unknown model
        assert!(cache.calculate_cost("unknown/model", 100, 100).await.is_none());
    }

    #[tokio::test]
    async fn test_zero_tokens_zero_cost() {
        let cache = PricingCache::new();
        cache.populate_index(&make_test_models()).await;

        let cost = cache
            .calculate_cost("openai/gpt-4o", 0, 0)
            .await
            .expect("model exists");
        assert!((cost - 0.0).abs() < f64::EPSILON);
    }

    #[test]
    fn test_parse_pricing_per_million() {
        // $3 per 1M tokens → "0.000003" per token
        let per_million = PricingCache::parse_pricing("0.000003").unwrap();
        assert!((per_million - 3.0).abs() < 0.001);
    }
}
