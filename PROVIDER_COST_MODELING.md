# Provider Cost Modeling Reference

This document provides detailed cost modeling for specific subscription and pay-as-you-go providers, implementing the "budget bucket" approach with depletion penalties.

---

## Core Cost Model

### Budget Bucket Abstraction

Each provider/plan is modeled as a "bucket" with:

```rust
pub struct BudgetBucket {
    // Pricing
    pub price_per_period: f64,           // USD per reset period
    pub base_cpm_input: f64,              // Cost per 1M input tokens
    pub base_cpm_output: f64,             // Cost per 1M output tokens

    // Limits
    pub hard_cap_tokens: u64,             // Maximum tokens in reset period
    pub soft_cap_tokens: Option<u64>,     // Warning threshold

    // State
    pub current_usage: u64,               // Tokens used this period
    pub window_start: Instant,            // When current period started
    pub reset_period: ResetPeriod,        // How often quota resets

    // Metadata
    pub trust_level: ProviderTrust,
    pub latency_class: LatencyClass,
}

#[derive(Debug, Clone, Copy)]
pub enum ResetPeriod {
    FiveHour,      // Claude Max windows
    Daily,         // Venice, Cerebras daily quotas
    Weekly,        // Claude Max weekly cap
    Monthly,       // Most subscriptions
}
```

### Effective Cost Calculation

The effective cost per million tokens increases as usage approaches the cap:

```rust
impl BudgetBucket {
    pub fn effective_cpm(&self, is_output: bool) -> f64 {
        let base_cpm = if is_output {
            self.base_cpm_output
        } else {
            self.base_cpm_input
        };

        // Usage fraction (0.0 to 1.0)
        let usage_fraction = self.current_usage as f64 / self.hard_cap_tokens as f64;

        // Depletion penalty: cost grows as we approach cap
        // penalty = 1 / (1 - usage_fraction + ε)
        let epsilon = 0.01;
        let penalty = 1.0 / (1.0 - usage_fraction + epsilon);

        base_cpm * penalty
    }

    pub fn estimate_request_cost(&self, input_tokens: usize, output_tokens: usize) -> f64 {
        let input_cost = (input_tokens as f64 / 1_000_000.0) * self.effective_cpm(false);
        let output_cost = (output_tokens as f64 / 1_000_000.0) * self.effective_cpm(true);
        input_cost + output_cost
    }

    pub fn is_available(&self, tokens: usize) -> bool {
        self.current_usage + tokens as u64 <= self.hard_cap_tokens
    }

    pub fn should_warn(&self) -> bool {
        if let Some(soft_cap) = self.soft_cap_tokens {
            self.current_usage >= soft_cap
        } else {
            false
        }
    }
}
```

---

## Provider-Specific Configurations

### Claude Max Plan

**Subscription Details:**
- **Price**: $20/month
- **Windows**: 5-hour windows, 5× multiplier (100 requests/window)
- **Weekly Cap**: 20× multiplier (1000 requests/week)
- **Models**: Claude 3.5 Sonnet, Claude 3 Opus

**Bucket Configuration:**

```toml
[[policy.providers]]
provider = "anthropic"
model = "claude-3.5-sonnet"
pricing_model = { Subscription = { monthly_price = 20.0 } }

# 5-hour window limits
cost_per_1m_input = 3.00    # Amortized from subscription
cost_per_1m_output = 15.00
hard_cap_tokens = 10_000_000  # Estimated: 100 prompts × ~100K tokens
soft_cap_tokens = 8_000_000   # Warn at 80%
reset_period = "FiveHour"
max_context_tokens = 200000

# Weekly backstop
[[policy.providers]]
provider = "anthropic"
model = "claude-3.5-sonnet-weekly"
hard_cap_tokens = 100_000_000  # 1000 prompts/week
reset_period = "Weekly"
```

**Cost Calculation:**
- Base CPM = $20 / 100M tokens = $0.20/M (amortized)
- At 50% usage → effective CPM = $0.20 × 2.0 = $0.40/M
- At 80% usage → effective CPM = $0.20 × 5.0 = $1.00/M
- At 95% usage → effective CPM = $0.20 × 20.0 = $4.00/M

**Behavior:** Router avoids Claude Max near end of window, prefers cheaper alternatives.

---

### Z.ai Coding Plan

**Subscription Details:**
- **Price**: $3/month
- **Quota**: ~5000 prompts per 5-hour window (GLM-4.x models)
- **Models**: GLM-4.6, GLM-4.5-Air

**Bucket Configuration:**

```toml
[[policy.providers]]
provider = "zai coding plan"
model = "glm-4.6"
pricing_model = { Subscription = { monthly_price = 3.0 } }
cost_per_1m_input = 0.03     # Very cheap amortized
cost_per_1m_output = 0.06
hard_cap_tokens = 5_000_000  # Conservative estimate
reset_period = "FiveHour"
max_context_tokens = 128000
latency_class = "Fast"
trust_level = "Restricted"

[[policy.providers]]
provider = "zai coding plan"
model = "glm-4.5-air"
cost_per_1m_input = 0.01     # Even cheaper
cost_per_1m_output = 0.02
hard_cap_tokens = 10_000_000  # Higher quota for air model
reset_period = "FiveHour"
max_context_tokens = 64000
latency_class = "Fast"
trust_level = "Restricted"
```

**Cost Calculation:**
- Base CPM = $3 / 5M tokens = $0.60/M (amortized for 4.6)
- Effective cost stays low until quota nearly exhausted
- Acts as "unlimited cheap tier" for most workloads

**Behavior:** Router heavily favors Z.ai for cost-sensitive simple/moderate tasks.

---

### Cerebras Code Pro/Max

**Subscription Details:**
- **Code Pro**: GLM-4.6, explicit tokens/day limit
- **Code Max**: Higher daily quota
- **Flat monthly pricing**

**Bucket Configuration:**

```toml
[[policy.providers]]
provider = "cerebras"
model = "glm-4.6"
pricing_model = { Subscription = { monthly_price = 30.0 } }  # Example
cost_per_1m_input = 0.05
cost_per_1m_output = 0.10
hard_cap_tokens = 100_000_000  # Daily limit
reset_period = "Daily"
max_context_tokens = 128000
tpm_limit = 1_000_000          # Tokens per minute
latency_class = "Fast"
trust_level = "Restricted"
```

**Cost Calculation:**
- Base CPM depends on daily quota
- TPM limit enforced separately
- Router respects TPM when selecting provider

**Behavior:** Good for high-volume workloads with predictable daily patterns.

---

### Venice GLM-4.6 "$2/day"

**Subscription Details:**
- **Price**: $2/day (no thinking tag)
- **Limitation**: Cannot use reasoning/thinking features
- **Effectively**: Flat-rate daily budget

**Bucket Configuration:**

```toml
[[policy.providers]]
provider = "venice"
model = "glm-4.6-no-thinking"
pricing_model = { Subscription = { monthly_price = 60.0 } }  # $2×30
cost_per_1m_input = 0.02      # Very cheap amortized
cost_per_1m_output = 0.04
hard_cap_tokens = 50_000_000  # Daily estimate
reset_period = "Daily"
max_context_tokens = 128000
latency_class = "Medium"
trust_level = "NonSensitiveOnly"

# Constraint: no thinking mode
requires_thinking = false
```

**Cost Calculation:**
- Base CPM = $2 / 50M = $0.04/M
- Extremely cheap for non-thinking workloads
- Router must check `ctx.has_thinking` and exclude if true

**Behavior:** Router uses Venice for simple, non-thinking tasks when cost weight is high.

---

### Gemini Pro Subscription

**Subscription Details:**
- **Price**: ~$20/month
- **Quota**: ~100 prompts/day (higher than free tier)
- **Models**: Gemini 3 Pro, Gemini 2.5 Pro

**Bucket Configuration:**

```toml
[[policy.providers]]
provider = "gemini"
model = "gemini-3-pro"
pricing_model = { Subscription = { monthly_price = 20.0 } }
cost_per_1m_input = 0.50      # Amortized
cost_per_1m_output = 1.50
hard_cap_tokens = 10_000_000  # 100 prompts × 100K tokens
reset_period = "Daily"
max_context_tokens = 1_000_000
rpm_limit = 60                 # Requests per minute
latency_class = "Medium"
trust_level = "Full"
```

**Cost Calculation:**
- Base CPM = $20 / (30 days × 10M) = $0.067/M
- Effective cost increases with daily usage
- RPM limit enforced via request pacing

**Behavior:** Router uses Gemini for high-context tasks when quota available.

---

### GPT Pro ($200/month)

**Subscription Details:**
- **Price**: $200/month
- **Quota**: "Unlimited" in UI (ChatGPT interface)
- **API Billing**: Separate, pay-as-you-go
- **Synthetic Quota**: Estimate ~200-500 prompts/day based on observed behavior

**Bucket Configuration:**

```toml
# UI-based usage (synthetic quota)
[[policy.providers]]
provider = "openai-pro-ui"
model = "gpt-4.5-turbo"
pricing_model = { Subscription = { monthly_price = 200.0 } }
cost_per_1m_input = 0.50      # Amortized (low)
cost_per_1m_output = 1.50
hard_cap_tokens = 100_000_000  # Generous daily estimate
reset_period = "Daily"
max_context_tokens = 128000
latency_class = "Medium"
trust_level = "Full"

# API usage (pay-as-you-go, separate billing)
[[policy.providers]]
provider = "openai"
model = "gpt-4.5-turbo"
pricing_model = "PayAsYouGo"
cost_per_1m_input = 5.00      # Actual API pricing
cost_per_1m_output = 15.00
max_context_tokens = 128000
tpm_limit = 2_000_000
rpm_limit = 500
latency_class = "Medium"
trust_level = "Full"
```

**Cost Calculation:**
- UI bucket: Very cheap amortized cost, large synthetic quota
- API bucket: True pay-as-you-go pricing
- Router prefers UI bucket when available

**Behavior:** Router uses GPT Pro UI quota for high-value tasks when other providers exhausted.

---

## Pay-As-You-Go Providers

For true API-based pricing (e.g., Venice API, Z.ai pay-as-you-go), use actual per-token rates:

```toml
[[policy.providers]]
provider = "venice-api"
model = "glm-4.6"
pricing_model = "PayAsYouGo"
cost_per_1m_input = 0.03      # Listed API price
cost_per_1m_output = 0.06
max_context_tokens = 128000
tpm_limit = 100_000
latency_class = "Medium"
trust_level = "NonSensitiveOnly"
```

**No Depletion Penalty:** Pay-as-you-go providers have no quota exhaustion, so effective CPM = base CPM always.

---

## Multi-Provider Cost Comparison

For a typical 10K input / 2K output token request:

| Provider | Plan Type | Base Cost | At 50% Quota | At 90% Quota | Risk Trust |
|----------|-----------|-----------|--------------|--------------|------------|
| Z.ai GLM-4.6 | Subscription | $0.0007 | $0.0014 | $0.0070 | Restricted |
| Z.ai GLM-4.5-Air | Subscription | $0.0002 | $0.0004 | $0.0020 | Restricted |
| Venice GLM-4.6 | Daily flat | $0.0003 | $0.0006 | $0.0030 | NonSensitive |
| Cerebras GLM-4.6 | Daily quota | $0.0007 | $0.0014 | $0.0070 | Restricted |
| Gemini 3 Pro | Daily quota | $0.0080 | $0.0160 | $0.0800 | Full |
| Claude Max Sonnet | 5hr window | $0.0500 | $0.1000 | $0.5000 | Full |
| GPT Pro UI | Daily quota | $0.0080 | $0.0160 | $0.0800 | Full |
| Venice API | Pay-as-you-go | $0.0004 | $0.0004 | $0.0004 | NonSensitive |
| OpenRouter GLM-4.6 | Pay-as-you-go | $0.0004 | $0.0004 | $0.0004 | Restricted |

**Observations:**
- Z.ai and Venice subscriptions are cheapest at low usage
- Claude Max becomes expensive near quota exhaustion
- Pay-as-you-go providers have stable cost regardless of usage
- High-trust providers (Claude, GPT, Gemini) cost more

---

## Router Behavior Examples

### Example 1: Cost-Optimized Simple Task

**Request:**
- Complexity: Simple
- Risk: Low
- Tokens: 5K input, 1K output

**Policy Weights:**
- Cost: 0.7, Complexity: 0.2, Risk: 0.1

**Candidate Scores:**
1. Z.ai GLM-4.5-Air: 0.95 (cheap + good match)
2. Venice GLM-4.6: 0.85 (cheap + overpowered)
3. Cerebras GLM-4.6: 0.75 (moderate cost)

**Selection:** Z.ai GLM-4.5-Air

---

### Example 2: High-Risk Complex Task

**Request:**
- Complexity: Complex
- Risk: High (shell commands detected)
- Tokens: 50K input, 10K output

**Policy Weights:**
- Cost: 0.2, Complexity: 0.3, Risk: 0.5

**Candidate Filtering:**
- Venice: ❌ NonSensitiveOnly (risk blocked)
- Z.ai: ❌ Restricted (risk blocked)
- Cerebras: ❌ Restricted (risk blocked)
- Gemini Pro: ✅ Full trust
- Claude Max: ✅ Full trust
- GPT Pro: ✅ Full trust

**Candidate Scores:**
1. Gemini Pro: 0.85 (good complexity match + trusted)
2. GPT Pro: 0.80 (good match + trusted)
3. Claude Max: 0.70 (at 80% quota, high penalty)

**Selection:** Gemini Pro

---

### Example 3: Near Quota Exhaustion

**System State:**
- Claude Max: 95% quota used (high penalty)
- Z.ai: 90% quota used (moderate penalty)
- GPT Pro: 40% quota used (low penalty)

**Request:**
- Complexity: Moderate
- Risk: Low
- Tokens: 20K input, 5K output

**Effective Costs:**
- Claude Max: $0.50 (20× penalty)
- Z.ai: $0.07 (10× penalty)
- GPT Pro: $0.16 (1.67× penalty)

**Selection:** GPT Pro (lowest effective cost despite higher base price)

---

## Implementation Notes

### 1. Usage Tracking Persistence

**Option A: In-Memory (Simple)**
```rust
// Reset on server restart
pub struct UsageTracker {
    buckets: HashMap<String, BucketUsage>,
}
```

**Option B: Persistent (Production)**
```rust
// Save to SQLite or file
pub struct PersistentUsageTracker {
    db: SqlitePool,
}

impl PersistentUsageTracker {
    async fn save_usage(&self, bucket: &str, usage: u64) {
        sqlx::query("UPDATE usage SET tokens = ? WHERE bucket = ?")
            .execute(&self.db).await;
    }
}
```

### 2. Quota Reset Scheduling

```rust
impl BucketUsage {
    pub fn check_and_reset(&mut self) {
        let elapsed = self.window_start.elapsed();
        let should_reset = match self.config.reset_period {
            ResetPeriod::FiveHour => elapsed >= Duration::from_secs(5 * 3600),
            ResetPeriod::Daily => elapsed >= Duration::from_secs(24 * 3600),
            ResetPeriod::Weekly => elapsed >= Duration::from_secs(7 * 24 * 3600),
            ResetPeriod::Monthly => {
                // Reset on 1st of month
                let now = chrono::Utc::now();
                now.day() == 1 && elapsed >= Duration::from_secs(24 * 3600)
            }
        };

        if should_reset {
            self.current_tokens = 0;
            self.current_requests = 0;
            self.window_start = Instant::now();
        }
    }
}
```

### 3. Rate Limiting Integration

```rust
impl BudgetBucket {
    pub fn check_rate_limits(&self, tokens: usize) -> Result<(), RateLimitError> {
        // Check TPM
        if let Some(tpm) = self.tpm_limit {
            let current_tpm = self.estimate_current_tpm();
            if current_tpm + tokens as u64 > tpm {
                return Err(RateLimitError::TpmExceeded);
            }
        }

        // Check RPM
        if let Some(rpm) = self.rpm_limit {
            let current_rpm = self.estimate_current_rpm();
            if current_rpm >= rpm {
                return Err(RateLimitError::RpmExceeded);
            }
        }

        Ok(())
    }
}
```

### 4. Dynamic Pricing Updates

```rust
// Allow hot-reloading of pricing data without restart
pub struct DynamicCostConfig {
    providers: Arc<RwLock<HashMap<String, ProviderCostConfig>>>,
}

impl DynamicCostConfig {
    pub async fn reload_from_api(&self) {
        // Fetch latest pricing from external source
        let new_pricing = fetch_provider_pricing().await;

        let mut providers = self.providers.write();
        for (key, config) in new_pricing {
            providers.insert(key, config);
        }
    }
}
```

---

## Future Enhancements

1. **Machine Learning Cost Prediction**
   - Train model on historical usage patterns
   - Predict optimal provider based on time of day, request type

2. **Multi-Tenant Budget Isolation**
   - Per-user or per-org budget buckets
   - Separate quota tracking

3. **Spot Pricing**
   - Integrate with real-time API pricing feeds
   - Respond to provider rate changes dynamically

4. **Intelligent Quota Distribution**
   - Allocate Claude Max windows to highest-value requests
   - Reserve capacity for priority users/tasks

5. **Cost Anomaly Detection**
   - Alert when effective cost exceeds thresholds
   - Suggest configuration changes to reduce spend

---

## Summary

This cost modeling approach:
- ✅ Normalizes diverse pricing models (subscription, pay-as-you-go, hybrid)
- ✅ Applies depletion penalties to avoid quota exhaustion
- ✅ Respects rate limits (RPM, TPM) per provider
- ✅ Enables cost-aware routing with configurable weights
- ✅ Supports complex multi-provider strategies

The router can now intelligently balance cost, capability, and trust across all available providers while respecting their unique quota and pricing structures.
