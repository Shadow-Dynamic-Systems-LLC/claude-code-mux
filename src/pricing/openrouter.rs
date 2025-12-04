use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::time::{Duration, SystemTime};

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

/// OpenRouter pricing cache manager
pub struct PricingCache {
    cache_path: PathBuf,
}

impl PricingCache {
    /// Create new pricing cache with default path
    pub fn new() -> Self {
        Self {
            cache_path: PathBuf::from(CACHE_FILE),
        }
    }

    /// Create pricing cache with custom path
    pub fn with_path(path: PathBuf) -> Self {
        Self { cache_path: path }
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

        let client = reqwest::Client::new();
        let response = client
            .get(OPENROUTER_MODELS_API)
            .header("User-Agent", "claude-code-mux/0.6.3")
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

    /// Get pricing data, using cache if fresh or fetching from API if stale
    pub async fn get_pricing(&self) -> Result<Vec<OpenRouterModel>> {
        if self.is_cache_fresh() {
            tracing::info!(
                "📦 Loading pricing from cache ({})",
                self.cache_path.display()
            );
            match self.load_from_cache() {
                Ok(models) => return Ok(models),
                Err(e) => {
                    tracing::warn!("⚠️  Failed to load cache, fetching fresh data: {}", e);
                }
            }
        } else {
            tracing::info!("🔄 Pricing cache is stale or missing, fetching fresh data");
        }

        // Fetch from API
        let models = self.fetch_from_api().await?;

        // Save to cache
        if let Err(e) = self.save_to_cache(&models) {
            tracing::warn!("⚠️  Failed to save pricing cache: {}", e);
        }

        Ok(models)
    }

    /// Force refresh pricing data from API
    pub async fn refresh(&self) -> Result<Vec<OpenRouterModel>> {
        tracing::info!("🔄 Force refreshing pricing data from OpenRouter API");
        let models = self.fetch_from_api().await?;
        self.save_to_cache(&models)?;
        Ok(models)
    }

    /// Convert pricing string to cost per million tokens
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
