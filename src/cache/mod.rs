use crate::models::AnthropicRequest;
use crate::providers::ProviderResponse;
use moka::sync::Cache;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::sync::Arc;
use std::time::Duration;

/// Configuration for response cache
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct CacheConfig {
    /// Enable caching
    pub enabled: bool,
    /// Maximum number of cached responses
    pub max_capacity: u64,
    /// Time-to-live for cache entries in seconds
    pub ttl_seconds: u64,
}

impl Default for CacheConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            max_capacity: 1000,
            ttl_seconds: 3600, // 1 hour
        }
    }
}

/// Cache statistics
#[derive(Debug, Clone, Serialize)]
pub struct CacheStats {
    /// Total number of cache hits
    pub hits: u64,
    /// Total number of cache misses
    pub misses: u64,
    /// Current number of entries in cache
    pub entry_count: u64,
    /// Hit rate percentage
    pub hit_rate: f64,
    /// Estimated memory usage in bytes
    pub estimated_size_bytes: u64,
}

/// Smart response cache for API responses
/// Only caches deterministic requests (temperature = 0 or None)
#[derive(Clone)]
pub struct ResponseCache {
    cache: Arc<Cache<String, ProviderResponse>>,
    enabled: bool,
    hits: Arc<std::sync::atomic::AtomicU64>,
    misses: Arc<std::sync::atomic::AtomicU64>,
}

impl ResponseCache {
    /// Create a new response cache with configuration
    pub fn new(config: CacheConfig) -> Self {
        let cache = Cache::builder()
            .max_capacity(config.max_capacity)
            .time_to_live(Duration::from_secs(config.ttl_seconds))
            .build();

        Self {
            cache: Arc::new(cache),
            enabled: config.enabled,
            hits: Arc::new(std::sync::atomic::AtomicU64::new(0)),
            misses: Arc::new(std::sync::atomic::AtomicU64::new(0)),
        }
    }

    /// Generate a cache key from request parameters
    /// Key includes: model + messages + temperature + max_tokens + system prompt
    pub fn generate_key(&self, request: &AnthropicRequest) -> String {
        let mut hasher = Sha256::new();

        // Hash model
        hasher.update(request.model.as_bytes());

        // Hash messages (content only, role + text)
        let messages_json = serde_json::to_string(&request.messages).unwrap_or_default();
        hasher.update(messages_json.as_bytes());

        // Hash system prompt if present
        if let Some(ref system) = request.system {
            let system_json = serde_json::to_string(system).unwrap_or_default();
            hasher.update(system_json.as_bytes());
        }

        // Hash temperature (important for determinism check)
        let temp = request.temperature.unwrap_or(1.0);
        hasher.update(temp.to_string().as_bytes());

        // Hash max_tokens
        hasher.update(request.max_tokens.to_string().as_bytes());

        // Hash top_p if present
        if let Some(top_p) = request.top_p {
            hasher.update(top_p.to_string().as_bytes());
        }

        // Hash top_k if present
        if let Some(top_k) = request.top_k {
            hasher.update(top_k.to_string().as_bytes());
        }

        let result = hasher.finalize();
        format!("{:x}", result)
    }

    /// Check if a request is deterministic (cacheable)
    /// Only cache requests with temperature = 0 or None (default is 1.0 in Anthropic API)
    pub fn is_cacheable(&self, request: &AnthropicRequest) -> bool {
        if !self.enabled {
            return false;
        }

        // Only cache if temperature is explicitly 0
        // (None or missing temperature defaults to 1.0, which is non-deterministic)
        matches!(request.temperature, Some(temp) if temp.abs() < f32::EPSILON)
    }

    /// Get a cached response if available
    pub fn get(&self, key: &str) -> Option<ProviderResponse> {
        if !self.enabled {
            return None;
        }

        let result = self.cache.get(key);

        if result.is_some() {
            self.hits.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            tracing::debug!("💾 Cache hit for key: {}...", &key[..16]);
        } else {
            self.misses.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            tracing::debug!("❌ Cache miss for key: {}...", &key[..16]);
        }

        result
    }

    /// Insert a response into the cache
    pub fn insert(&self, key: String, response: ProviderResponse) {
        if !self.enabled {
            return;
        }

        self.cache.insert(key.clone(), response);
        tracing::debug!("💾 Cached response for key: {}...", &key[..16]);
    }

    /// Get cache statistics
    pub fn stats(&self) -> CacheStats {
        let hits = self.hits.load(std::sync::atomic::Ordering::Relaxed);
        let misses = self.misses.load(std::sync::atomic::Ordering::Relaxed);
        let total_requests = hits + misses;

        let hit_rate = if total_requests > 0 {
            (hits as f64 / total_requests as f64) * 100.0
        } else {
            0.0
        };

        // Estimate memory usage (rough approximation)
        // Average response size ~2KB, cache metadata ~100 bytes
        let entry_count = self.cache.entry_count();
        let estimated_size_bytes = entry_count * (2048 + 100);

        CacheStats {
            hits,
            misses,
            entry_count,
            hit_rate,
            estimated_size_bytes,
        }
    }

    /// Clear all cached responses
    pub fn clear(&self) {
        if !self.enabled {
            return;
        }

        self.cache.invalidate_all();
        tracing::info!("🗑️  Cache cleared");
    }

    /// Check if cache is enabled
    #[allow(dead_code)]
    pub fn is_enabled(&self) -> bool {
        self.enabled
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{Message, MessageContent};

    fn create_test_request(temperature: Option<f32>) -> AnthropicRequest {
        AnthropicRequest {
            model: "claude-sonnet-4.5".to_string(),
            messages: vec![Message {
                role: "user".to_string(),
                content: MessageContent::Text("Hello".to_string()),
            }],
            max_tokens: 100,
            temperature,
            system: None,
            thinking: None,
            stream: Some(false),
            top_p: None,
            top_k: None,
            stop_sequences: None,
            metadata: None,
            tools: None,
        }
    }

    #[test]
    fn test_cache_key_generation() {
        let config = CacheConfig::default();
        let cache = ResponseCache::new(config);

        let req1 = create_test_request(Some(0.0));
        let req2 = create_test_request(Some(0.0));
        let req3 = create_test_request(Some(0.5));

        let key1 = cache.generate_key(&req1);
        let key2 = cache.generate_key(&req2);
        let key3 = cache.generate_key(&req3);

        // Same request should generate same key
        assert_eq!(key1, key2);

        // Different temperature should generate different key
        assert_ne!(key1, key3);

        // Keys should be 64 character hex strings (SHA-256)
        assert_eq!(key1.len(), 64);
    }

    #[test]
    fn test_is_cacheable() {
        let config = CacheConfig::default();
        let cache = ResponseCache::new(config);

        // Temperature = 0 is cacheable
        let req1 = create_test_request(Some(0.0));
        assert!(cache.is_cacheable(&req1));

        // Temperature > 0 is not cacheable
        let req2 = create_test_request(Some(0.7));
        assert!(!cache.is_cacheable(&req2));

        // No temperature (None) is not cacheable (defaults to 1.0)
        let req3 = create_test_request(None);
        assert!(!cache.is_cacheable(&req3));
    }

    #[test]
    fn test_cache_disabled() {
        let config = CacheConfig {
            enabled: false,
            ..Default::default()
        };
        let cache = ResponseCache::new(config);

        let req = create_test_request(Some(0.0));

        // Should not be cacheable when disabled
        assert!(!cache.is_cacheable(&req));
        assert!(!cache.is_enabled());
    }
}
