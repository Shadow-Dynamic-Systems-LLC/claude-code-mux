# Policy Engine Implementation Plan

## Overview

This document outlines the plan to add complexity/cost/risk-aware routing to claude-code-mux while maintaining full backward compatibility with the existing Anthropic-compatible API.

## Architecture Goals

1. **Centralized Decision Making**: All routing decisions flow through a single `PolicyEngine` that evaluates requests and selects optimal routes
2. **Zero Downstream Changes**: External API remains Anthropic-compatible; all changes are internal
3. **Configurable Policies**: Cost bands, complexity rules, and risk policies defined in TOML configuration
4. **Intelligent Fallback**: Preserve existing priority-based fallback while adding policy-driven selection
5. **Observable**: Metrics for every decision dimension (complexity, cost, risk)

---

## Phase 1: Core Infrastructure

### 1.1 RoutingPolicy Trait

**File**: `src/router/policy.rs` (new)

```rust
/// Represents the outcome of a routing policy evaluation
pub struct RouteDecision {
    pub provider: String,
    pub model: String,
    pub max_tokens: Option<u32>,
    pub flags: RouteFlags,
    pub rationale: String,  // For observability
    pub estimated_cost: f64,
}

pub struct RouteFlags {
    pub allow_untrusted_providers: bool,
    pub high_risk_only_trusted: bool,
    pub prefer_low_latency: bool,
}

/// Core trait for routing policy implementations
pub trait RoutingPolicy: Send + Sync {
    fn choose_route(&self, ctx: &RequestContext) -> Result<RouteDecision>;
    fn name(&self) -> &str;
}
```

### 1.2 RequestContext Extension

**File**: `src/router/context.rs` (new)

```rust
use crate::server::AnthropicRequest;

pub struct RequestContext {
    // Original request
    pub request: AnthropicRequest,

    // Complexity metadata
    pub token_estimate: usize,
    pub requested_output_tokens: usize,
    pub task_complexity: TaskComplexity,

    // Request characteristics
    pub temperature: f32,
    pub top_p: f32,
    pub has_tools: bool,
    pub tool_count: usize,
    pub file_count: usize,
    pub has_thinking: bool,

    // Risk assessment
    pub risk_level: RiskLevel,
    pub contains_shell_commands: bool,
    pub touching_sensitive_paths: bool,

    // Metadata from headers
    pub origin_tag: Option<String>,
    pub budget_override: Option<f64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaskComplexity {
    Simple,     // Short prompt, no tools, single file
    Moderate,   // Medium length, some code, basic tools
    Complex,    // Long context, multi-file, planning
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RiskLevel {
    Low,     // No tools, read-only operations
    Medium,  // Basic tools, limited write access
    High,    // Shell commands, sensitive file access
}

impl RequestContext {
    pub fn from_request(req: AnthropicRequest) -> Self {
        let token_estimate = Self::estimate_tokens(&req);
        let task_complexity = Self::classify_complexity(&req, token_estimate);
        let risk_level = Self::assess_risk(&req);

        Self {
            requested_output_tokens: req.max_tokens.unwrap_or(4096) as usize,
            token_estimate,
            task_complexity,
            temperature: req.temperature.unwrap_or(1.0),
            top_p: req.top_p.unwrap_or(1.0),
            has_tools: !req.tools.as_ref().map_or(true, |t| t.is_empty()),
            tool_count: req.tools.as_ref().map_or(0, |t| t.len()),
            file_count: Self::count_files(&req),
            has_thinking: req.thinking.as_ref().map_or(false, |t| t.type_field == "enabled"),
            risk_level,
            contains_shell_commands: Self::detect_shell_commands(&req),
            touching_sensitive_paths: Self::detect_sensitive_paths(&req),
            request: req,
            origin_tag: None,
            budget_override: None,
        }
    }

    fn estimate_tokens(req: &AnthropicRequest) -> usize {
        // Simple heuristic: ~4 chars per token
        let mut total = 0;

        // System prompt
        if let Some(sys) = &req.system {
            for block in sys {
                if let Some(text) = block.get("text").and_then(|v| v.as_str()) {
                    total += text.len() / 4;
                }
            }
        }

        // Messages
        for msg in &req.messages {
            if let Some(content) = &msg.content {
                match content {
                    crate::server::MessageContent::Text(text) => {
                        total += text.len() / 4;
                    }
                    crate::server::MessageContent::Blocks(blocks) => {
                        for block in blocks {
                            match block {
                                crate::server::ContentBlock::Text { text } => {
                                    total += text.len() / 4;
                                }
                                _ => total += 100, // Rough estimate for other blocks
                            }
                        }
                    }
                }
            }
        }

        total
    }

    fn classify_complexity(req: &AnthropicRequest, tokens: usize) -> TaskComplexity {
        // Complex: long context OR multi-file OR planning hints
        if tokens > 10000
            || Self::count_files(req) > 3
            || Self::has_planning_keywords(req) {
            return TaskComplexity::Complex;
        }

        // Simple: short, no tools, single file
        if tokens < 2000
            && req.tools.as_ref().map_or(true, |t| t.is_empty())
            && Self::count_files(req) <= 1 {
            return TaskComplexity::Simple;
        }

        TaskComplexity::Moderate
    }

    fn assess_risk(req: &AnthropicRequest) -> RiskLevel {
        if Self::detect_shell_commands(req) || Self::detect_sensitive_paths(req) {
            return RiskLevel::High;
        }

        if !req.tools.as_ref().map_or(true, |t| t.is_empty()) {
            return RiskLevel::Medium;
        }

        RiskLevel::Low
    }

    fn count_files(_req: &AnthropicRequest) -> usize {
        // TODO: Implement file counting from message content
        0
    }

    fn has_planning_keywords(_req: &AnthropicRequest) -> bool {
        // TODO: Scan for "plan", "design", "architect", etc.
        false
    }

    fn detect_shell_commands(_req: &AnthropicRequest) -> bool {
        // TODO: Scan tools for bash/shell tool usage
        false
    }

    fn detect_sensitive_paths(_req: &AnthropicRequest) -> bool {
        // TODO: Scan for /etc, ~/.ssh, credentials, etc.
        false
    }
}
```

### 1.3 Provider Cost Metadata

**File**: `src/router/cost.rs` (new)

```rust
use std::collections::HashMap;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProviderCostConfig {
    pub provider: String,
    pub model: String,

    // Pricing per 1M tokens
    pub cost_per_1m_input: f64,
    pub cost_per_1m_output: f64,

    // Subscription/quota info
    pub pricing_model: PricingModel,
    pub reset_period: ResetPeriod,

    // Limits
    pub max_context_tokens: u32,
    pub hard_cap_tokens: Option<u64>,  // For subscription buckets
    pub rpm_limit: Option<u32>,
    pub tpm_limit: Option<u64>,

    // Quality metadata
    pub latency_class: LatencyClass,
    pub trust_level: ProviderTrust,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum PricingModel {
    PayAsYouGo,
    Subscription { monthly_price: f64 },
    Hybrid { base_price: f64, overage_rate: f64 },
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub enum ResetPeriod {
    FiveHour,
    Daily,
    Weekly,
    Monthly,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub enum LatencyClass {
    Fast,      // < 1s to first token
    Medium,    // 1-3s
    Slow,      // > 3s
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ProviderTrust {
    Full,                // First-party, self-hosted
    Restricted,          // Trusted third-party
    NonSensitiveOnly,    // Untrusted, avoid sensitive data
}

/// Tracks usage across reset periods
pub struct UsageTracker {
    buckets: HashMap<String, BucketUsage>,
}

#[derive(Debug, Clone)]
struct BucketUsage {
    current_tokens: u64,
    current_requests: u32,
    window_start: std::time::Instant,
    config: ProviderCostConfig,
}

impl UsageTracker {
    pub fn new() -> Self {
        Self {
            buckets: HashMap::new(),
        }
    }

    pub fn register_provider(&mut self, config: ProviderCostConfig) {
        let key = format!("{}:{}", config.provider, config.model);
        self.buckets.insert(key, BucketUsage {
            current_tokens: 0,
            current_requests: 0,
            window_start: std::time::Instant::now(),
            config,
        });
    }

    pub fn record_usage(&mut self, provider: &str, model: &str, tokens: u64) {
        let key = format!("{}:{}", provider, model);
        if let Some(bucket) = self.buckets.get_mut(&key) {
            bucket.current_tokens += tokens;
            bucket.current_requests += 1;
        }
    }

    pub fn effective_cost(&self, provider: &str, model: &str,
                          input_tokens: usize, output_tokens: usize) -> f64 {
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
            let penalty = 1.0 / (1.0 - usage_fraction + 0.01);
            return base_cost * penalty;
        }

        base_cost
    }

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

        // Check TPM limit
        if let Some(tpm) = bucket.config.tpm_limit {
            if bucket.current_tokens + tokens as u64 > tpm {
                return false;
            }
        }

        true
    }
}
```

---

## Phase 2: Policy Implementation

### 2.1 ConfigDrivenPolicy

**File**: `src/router/policy.rs`

```rust
use super::context::*;
use super::cost::*;
use std::sync::Arc;
use parking_lot::RwLock;

pub struct ConfigDrivenPolicy {
    cost_config: CostPolicyConfig,
    complexity_config: ComplexityPolicyConfig,
    risk_config: RiskPolicyConfig,
    usage_tracker: Arc<RwLock<UsageTracker>>,
}

#[derive(Debug, Clone)]
pub struct CostPolicyConfig {
    pub max_cost_per_request: f64,
    pub default_budget: f64,
    pub cost_weight: f64,  // Weight in scoring function
}

#[derive(Debug, Clone)]
pub struct ComplexityPolicyConfig {
    pub simple_models: Vec<String>,
    pub moderate_models: Vec<String>,
    pub complex_models: Vec<String>,
    pub complexity_weight: f64,
}

#[derive(Debug, Clone)]
pub struct RiskPolicyConfig {
    pub high_risk_allowed_providers: Vec<String>,
    pub medium_risk_allowed_providers: Vec<String>,
    pub risk_weight: f64,
}

impl ConfigDrivenPolicy {
    pub fn new(
        cost_config: CostPolicyConfig,
        complexity_config: ComplexityPolicyConfig,
        risk_config: RiskPolicyConfig,
    ) -> Self {
        Self {
            cost_config,
            complexity_config,
            risk_config,
            usage_tracker: Arc::new(RwLock::new(UsageTracker::new())),
        }
    }

    fn score_candidate(&self, ctx: &RequestContext, provider: &str, model: &str) -> f64 {
        let tracker = self.usage_tracker.read();

        // Cost score (cheaper is better, 0.0 - 1.0)
        let cost = tracker.effective_cost(
            provider,
            model,
            ctx.token_estimate,
            ctx.requested_output_tokens
        );
        let cost_score = if cost > self.cost_config.max_cost_per_request {
            0.0  // Over budget
        } else {
            1.0 - (cost / self.cost_config.max_cost_per_request).min(1.0)
        };

        // Complexity score (match between task and model capability)
        let complexity_score = self.complexity_match_score(ctx, model);

        // Risk score (allowed for risk level)
        let risk_score = self.risk_compatibility_score(ctx, provider);

        // Weighted total
        self.cost_config.cost_weight * cost_score
            + self.complexity_config.complexity_weight * complexity_score
            + self.risk_config.risk_weight * risk_score
    }

    fn complexity_match_score(&self, ctx: &RequestContext, model: &str) -> f64 {
        match ctx.task_complexity {
            TaskComplexity::Simple => {
                if self.complexity_config.simple_models.contains(&model.to_string()) {
                    1.0
                } else {
                    0.5  // Can use, but wasteful
                }
            }
            TaskComplexity::Moderate => {
                if self.complexity_config.moderate_models.contains(&model.to_string()) {
                    1.0
                } else {
                    0.7
                }
            }
            TaskComplexity::Complex => {
                if self.complexity_config.complex_models.contains(&model.to_string()) {
                    1.0
                } else {
                    0.3  // Might not be capable
                }
            }
        }
    }

    fn risk_compatibility_score(&self, ctx: &RequestContext, provider: &str) -> f64 {
        match ctx.risk_level {
            RiskLevel::Low => 1.0,  // All providers OK
            RiskLevel::Medium => {
                if self.risk_config.medium_risk_allowed_providers.contains(&provider.to_string()) {
                    1.0
                } else {
                    0.0  // Not allowed
                }
            }
            RiskLevel::High => {
                if self.risk_config.high_risk_allowed_providers.contains(&provider.to_string()) {
                    1.0
                } else {
                    0.0  // Blocked
                }
            }
        }
    }
}

impl RoutingPolicy for ConfigDrivenPolicy {
    fn choose_route(&self, ctx: &RequestContext) -> Result<RouteDecision> {
        // Get all candidate models from config
        let candidates = self.get_candidates(ctx)?;

        // Score each candidate
        let mut scored: Vec<_> = candidates
            .into_iter()
            .map(|(provider, model)| {
                let score = self.score_candidate(ctx, &provider, &model);
                (provider, model, score)
            })
            .collect();

        // Sort by score descending
        scored.sort_by(|a, b| b.2.partial_cmp(&a.2).unwrap());

        // Take best candidate
        let (provider, model, score) = scored
            .first()
            .ok_or_else(|| anyhow::anyhow!("No valid candidates"))?;

        // Check availability
        let tracker = self.usage_tracker.read();
        if !tracker.is_available(provider, model, ctx.token_estimate + ctx.requested_output_tokens) {
            // Fall back to next candidate
            // TODO: Implement proper fallback chain
        }

        Ok(RouteDecision {
            provider: provider.clone(),
            model: model.clone(),
            max_tokens: Some(ctx.requested_output_tokens as u32),
            flags: RouteFlags {
                allow_untrusted_providers: ctx.risk_level == RiskLevel::Low,
                high_risk_only_trusted: ctx.risk_level == RiskLevel::High,
                prefer_low_latency: ctx.task_complexity == TaskComplexity::Simple,
            },
            rationale: format!(
                "Selected {}/{} (score: {:.2}) for {} task with {} risk",
                provider, model, score,
                format!("{:?}", ctx.task_complexity),
                format!("{:?}", ctx.risk_level)
            ),
            estimated_cost: tracker.effective_cost(
                provider,
                model,
                ctx.token_estimate,
                ctx.requested_output_tokens
            ),
        })
    }

    fn name(&self) -> &str {
        "ConfigDrivenPolicy"
    }
}
```

---

## Phase 3: Configuration Schema

### 3.1 Extended TOML Configuration

Add to `config/default.example.toml`:

```toml
[policy]
enabled = true  # Enable policy engine (vs. legacy routing)

[policy.cost]
max_cost_per_request = 0.50  # USD
default_budget = 0.10
cost_weight = 0.4  # Weight in scoring (0.0 - 1.0)

[policy.complexity]
complexity_weight = 0.4

# Model tiers by complexity
simple_models = ["glm-4.5-air", "gpt-4o-mini"]
moderate_models = ["glm-4.6", "claude-3.5-sonnet"]
complex_models = ["kimi-for-coding", "claude-opus-4"]

[policy.risk]
risk_weight = 0.2

# Providers trusted for different risk levels
high_risk_allowed = ["anthropic", "openai"]  # Only first-party for high risk
medium_risk_allowed = ["anthropic", "openai", "zai coding plan"]

# Provider cost metadata
[[policy.providers]]
provider = "zai coding plan"
model = "glm-4.6"
cost_per_1m_input = 0.03
cost_per_1m_output = 0.06
pricing_model = { Subscription = { monthly_price = 3.0 } }
reset_period = "FiveHour"
hard_cap_tokens = 5000000  # Estimated from prompts/day
max_context_tokens = 128000
latency_class = "Fast"
trust_level = "Restricted"

[[policy.providers]]
provider = "openrouter"
model = "z-ai/glm-4.6"
cost_per_1m_input = 0.03
cost_per_1m_output = 0.06
pricing_model = "PayAsYouGo"
max_context_tokens = 128000
latency_class = "Medium"
trust_level = "Restricted"
tpm_limit = 100000

[[policy.providers]]
provider = "anthropic"
model = "claude-3.5-sonnet"
cost_per_1m_input = 3.00
cost_per_1m_output = 15.00
pricing_model = { Subscription = { monthly_price = 20.0 } }
reset_period = "FiveHour"
hard_cap_tokens = 10000000  # 5x multiplier estimate
max_context_tokens = 200000
latency_class = "Medium"
trust_level = "Full"
```

### 3.2 Configuration Parsing

**File**: `src/cli/mod.rs` (extend existing)

```rust
#[derive(Debug, Clone, Deserialize)]
pub struct PolicyConfig {
    pub enabled: bool,
    pub cost: CostPolicyConfig,
    pub complexity: ComplexityPolicyConfig,
    pub risk: RiskPolicyConfig,
    pub providers: Vec<ProviderCostConfig>,
}
```

---

## Phase 4: Integration

### 4.1 Hook into Request Handler

**File**: `src/server/mod.rs` (modify `handle_messages`)

**Before** (lines 620-638):
```rust
// 2. Route the model
let decision = router.route(&req);
let model_name = decision.model_name.clone();
```

**After**:
```rust
// 2. Build request context for policy evaluation
let mut ctx = RequestContext::from_request(req.clone());

// Extract budget override from header
if let Some(budget) = headers.get("X-Max-Cost") {
    if let Ok(val) = budget.to_str().and_then(|s| s.parse::<f64>()) {
        ctx.budget_override = Some(val);
    }
}

// 3. Apply routing policy
let policy_decision = if config.policy.enabled {
    policy_engine.choose_route(&ctx)?
} else {
    // Legacy routing
    let route_decision = router.route(&req);
    RouteDecision::from_legacy(route_decision, &config)
};

let model_name = policy_decision.model.clone();
```

### 4.2 Provider Selection Override

**File**: `src/server/mod.rs` (modify lines 670-746)

**Before**:
```rust
// Try each mapping in priority order
for mapping in &model_config.mappings {
    // ...
}
```

**After**:
```rust
// If policy engine provided specific provider, use it
let mappings = if config.policy.enabled {
    // Filter to policy-selected provider
    model_config.mappings.iter()
        .filter(|m| m.provider == policy_decision.provider)
        .collect()
} else {
    // Use all mappings in priority order
    model_config.mappings.iter().collect()
};

for mapping in mappings {
    // ...existing code...
}
```

### 4.3 Usage Tracking

**File**: `src/server/mod.rs` (after successful response)

```rust
// Record usage for policy engine
if config.policy.enabled {
    let total_tokens = response.usage.as_ref()
        .map(|u| u.input_tokens + u.output_tokens)
        .unwrap_or(0);
    policy_engine.record_usage(
        &policy_decision.provider,
        &policy_decision.model,
        total_tokens as u64
    );
}
```

---

## Phase 5: Observability

### 5.1 Metrics

**File**: `src/router/metrics.rs` (new)

```rust
use prometheus::{IntCounterVec, HistogramVec, Registry};

pub struct PolicyMetrics {
    pub decisions_total: IntCounterVec,
    pub cost_distribution: HistogramVec,
    pub complexity_distribution: IntCounterVec,
    pub risk_distribution: IntCounterVec,
}

impl PolicyMetrics {
    pub fn new(registry: &Registry) -> Self {
        let decisions = IntCounterVec::new(
            opts!("policy_decisions_total", "Total routing decisions"),
            &["provider", "model", "complexity", "risk"]
        ).unwrap();

        let cost = HistogramVec::new(
            histogram_opts!("policy_estimated_cost", "Estimated cost per request"),
            &["provider", "model"]
        ).unwrap();

        registry.register(Box::new(decisions.clone())).unwrap();
        registry.register(Box::new(cost.clone())).unwrap();

        Self {
            decisions_total: decisions,
            cost_distribution: cost,
            // ...
        }
    }

    pub fn record_decision(&self, decision: &RouteDecision, ctx: &RequestContext) {
        self.decisions_total
            .with_label_values(&[
                &decision.provider,
                &decision.model,
                &format!("{:?}", ctx.task_complexity),
                &format!("{:?}", ctx.risk_level),
            ])
            .inc();

        self.cost_distribution
            .with_label_values(&[&decision.provider, &decision.model])
            .observe(decision.estimated_cost);
    }
}
```

### 5.2 Logging

Add structured logging to policy decisions:

```rust
tracing::info!(
    provider = %decision.provider,
    model = %decision.model,
    complexity = ?ctx.task_complexity,
    risk = ?ctx.risk_level,
    cost = decision.estimated_cost,
    rationale = %decision.rationale,
    "Policy routing decision"
);
```

---

## Phase 6: Testing

### 6.1 Unit Tests

**File**: `src/router/policy_tests.rs`

Test cases:
- ✅ Simple task → cheap model selection
- ✅ Complex task → capable model selection
- ✅ High risk → trusted provider only
- ✅ Budget constraints → downgrade to cheaper model
- ✅ Quota exhaustion → fallback to alternative provider
- ✅ Cost penalty near cap limits

### 6.2 Integration Tests

**File**: `tests/policy_integration.rs`

Scenarios:
- ✅ Full request pipeline with policy enabled
- ✅ Fallback to legacy routing when policy disabled
- ✅ Provider failover on quota exhaustion
- ✅ Header-based budget override
- ✅ Metrics collection and reporting

### 6.3 Load Testing

Validate:
- Latency impact of policy evaluation (target: <10ms)
- Concurrent request handling with usage tracking
- Memory usage with usage tracker state

---

## Migration Path

### Stage 1: Parallel Operation
- Deploy with `policy.enabled = false`
- Policy engine evaluates but doesn't affect routing
- Compare legacy vs. policy decisions in metrics

### Stage 2: Gradual Rollout
- Enable policy for specific models or routes
- Monitor cost savings and quality metrics
- Iterate on policy weights

### Stage 3: Full Cutover
- Enable policy globally
- Remove legacy routing code path
- Optimize policy evaluation performance

---

## Configuration Examples

### Example 1: Cost-Optimized Setup

```toml
[policy.cost]
max_cost_per_request = 0.10
cost_weight = 0.7  # Prioritize cost savings

[policy.complexity]
complexity_weight = 0.2  # Less weight on perfect match

simple_models = ["glm-4.5-air"]
moderate_models = ["glm-4.6"]
complex_models = ["glm-4.6"]  # Use same model for complex
```

### Example 2: Quality-Optimized Setup

```toml
[policy.cost]
max_cost_per_request = 1.00  # Higher budget
cost_weight = 0.2

[policy.complexity]
complexity_weight = 0.6  # Prioritize capability match

simple_models = ["gpt-4o-mini"]
moderate_models = ["claude-3.5-sonnet"]
complex_models = ["claude-opus-4", "kimi-for-coding"]
```

### Example 3: Security-First Setup

```toml
[policy.risk]
risk_weight = 0.5  # High weight on trust

high_risk_allowed = ["anthropic"]  # Only Anthropic for sensitive
medium_risk_allowed = ["anthropic", "openai"]

[policy.cost]
cost_weight = 0.3
```

---

## Open Questions

1. **Token Estimation Accuracy**: Current heuristic is ~4 chars/token. Should we integrate a proper tokenizer?

2. **Usage Tracker Persistence**: Should usage state persist across restarts, or reset?

3. **Multi-Tenant Support**: How to track budgets per user/org if needed?

4. **Dynamic Pricing Updates**: Mechanism to update provider costs without restart?

5. **Policy DSL**: Should we support more complex policy expressions (e.g., "if risk=high AND cost>0.50 then provider=anthropic")?

6. **Fallback Strategy**: When policy finds no valid candidates, should we:
   - Return error?
   - Fall back to legacy routing?
   - Relax constraints iteratively?

---

## Success Criteria

1. ✅ Zero breaking changes to external API
2. ✅ Policy decisions complete in <10ms P99
3. ✅ Cost reduction of 30%+ on typical workload
4. ✅ Complexity mismatches <5% (verified via metrics)
5. ✅ High-risk requests never reach untrusted providers
6. ✅ Configurable via TOML without code changes
7. ✅ Comprehensive observability (metrics, logs, tracing)

---

## Timeline Estimate

- **Phase 1-2**: Core infrastructure & policy implementation (~3-4 days)
- **Phase 3**: Configuration schema & parsing (~1 day)
- **Phase 4**: Integration with request handler (~2 days)
- **Phase 5**: Observability & metrics (~1 day)
- **Phase 6**: Testing & validation (~2 days)
- **Total**: ~9-10 days for complete implementation

---

## Next Steps

1. Review this plan and address open questions
2. Validate configuration schema with sample workloads
3. Prototype Phase 1 (trait + context) to validate approach
4. Iterate on cost modeling with real provider data
5. Implement and test incrementally
