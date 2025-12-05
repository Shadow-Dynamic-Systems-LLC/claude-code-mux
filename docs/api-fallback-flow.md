# Claude Code Mux API Fallback System Flow Diagram

## Overview
This document describes the complete API fallback system for Claude Code Mux, showing how requests are routed through multiple providers with intelligent failover.

## High-Level Architecture

```
┌─────────────────────────────────────────────────────────────────────┐
│                        INCOMING REQUEST                              │
│                     (model: claude-sonnet-4.5)                       │
└────────────────────────────────┬────────────────────────────────────┘
                                 │
                                 ▼
┌─────────────────────────────────────────────────────────────────────┐
│                      ROUTING ENGINE                                  │
│  • Parse model name                                                  │
│  • Check router configuration (default: claude-sonnet-4.5)          │
│  • Load model mappings with priorities                              │
└────────────────────────────────┬────────────────────────────────────┘
                                 │
                                 ▼
┌─────────────────────────────────────────────────────────────────────┐
│                      POLICY ENGINE                                   │
│  • Analyze task complexity (Simple/Moderate/Complex)                │
│  • Assess risk level (Low/Medium/High)                              │
│  • Calculate 4D routing score:                                      │
│    - Capability match (60%)                                         │
│    - Cost efficiency (20%)                                          │
│    - Risk compatibility (10%)                                       │
│    - Complexity handling (10%)                                      │
│  • Select provider from policy configuration                        │
└────────────────────────────────┬────────────────────────────────────┘
                                 │
                                 ▼
┌─────────────────────────────────────────────────────────────────────┐
│                  PRIORITY-BASED FALLBACK                             │
│                                                                      │
│  Priority 1: ANTHROPIC                                              │
│  ├─ Provider: anthropic                                             │
│  ├─ Model: claude-sonnet-4-20250514                                 │
│  ├─ Auth: OAuth Bearer Token (auto-refresh)                         │
│  └─ Endpoint: https://api.anthropic.com/v1/messages                 │
│                                                                      │
│  Priority 2: OPENROUTER                                             │
│  ├─ Provider: openrouter                                            │
│  ├─ Model: anthropic/claude-sonnet-4-20250514                       │
│  ├─ Auth: API Key (x-api-key)                                       │
│  ├─ Endpoint: https://openrouter.ai/api/v1/messages                 │
│  └─ Headers: HTTP-Referer, X-Title                                  │
│                                                                      │
│  Priority 3: Z.AI (GLM-4.6)                                         │
│  ├─ Provider: zai                                                   │
│  ├─ Model: glm-4.6                                                  │
│  ├─ Auth: API Key                                                   │
│  └─ Endpoint: https://api.z.ai/api/coding/paas/v4/chat/completions │
│                                                                      │
└─────────────────────────────────────────────────────────────────────┘
```

## Detailed Request Flow

```
START: Request for claude-sonnet-4.5
│
├─► STEP 1: Route to Model Mapping
│   └─► Found 3 provider mappings (priorities: 1, 2, 3)
│
├─► STEP 2: Policy Engine Analysis
│   ├─ Task Complexity: Complex
│   ├─ Risk Level: High
│   ├─ Capability Requirements: ["code", "reasoning", "writing"]
│   └─► Selected: anthropic (score: 0.58, cost: $0.45)
│
├─► STEP 3: Try Priority 1 - ANTHROPIC
│   ├─ Build Request:
│   │  ├─ URL: https://api.anthropic.com/v1/messages
│   │  ├─ Headers:
│   │  │  ├─ Authorization: Bearer {oauth_token}
│   │  │  ├─ anthropic-version: 2023-06-01
│   │  │  ├─ anthropic-beta: oauth-2025-04-20,...
│   │  │  └─ Content-Type: application/json
│   │  └─ Body: {model: claude-sonnet-4-20250514, ...}
│   │
│   ├─ Send Request
│   │
│   ├─► SUCCESS? (HTTP 200)
│   │   ├─ YES ──► Return Response ──► END ✅
│   │   │
│   │   └─ NO ──► Check Error Type
│   │       │
│   │       ├─ 401 Unauthorized
│   │       │  ├─ Check OAuth token expiration
│   │       │  ├─ Attempt token refresh
│   │       │  └─► If refresh fails: FALLBACK ⬇️
│   │       │
│   │       ├─ 429 Rate Limit ⚠️
│   │       │  ├─ Log: "rate_limit_error"
│   │       │  └─► FALLBACK to Priority 2 ⬇️
│   │       │
│   │       ├─ 500/502/503 Server Error
│   │       │  └─► FALLBACK to Priority 2 ⬇️
│   │       │
│   │       └─ Network Timeout
│   │          └─► FALLBACK to Priority 2 ⬇️
│
├─► STEP 4: Try Priority 2 - OPENROUTER
│   ├─ Build Request:
│   │  ├─ URL: https://openrouter.ai/api/v1/messages
│   │  ├─ Headers:
│   │  │  ├─ x-api-key: {api_key}
│   │  │  ├─ anthropic-version: 2023-06-01
│   │  │  ├─ HTTP-Referer: https://github.com/bahkchanhee/claude-code-mux
│   │  │  ├─ X-Title: Claude Code Mux
│   │  │  └─ Content-Type: application/json
│   │  └─ Body: {model: anthropic/claude-sonnet-4-20250514, ...}
│   │
│   ├─ Send Request
│   │
│   ├─► SUCCESS? (HTTP 200)
│   │   ├─ YES ──► Return Response ──► END ✅
│   │   │
│   │   └─ NO ──► Check Error Type
│   │       │
│   │       ├─ 401 Unauthorized
│   │       │  └─► FALLBACK to Priority 3 ⬇️
│   │       │
│   │       ├─ 429 Rate Limit
│   │       │  └─► FALLBACK to Priority 3 ⬇️
│   │       │
│   │       ├─ 402 Payment Required
│   │       │  ├─ Log: "Insufficient credits"
│   │       │  └─► FALLBACK to Priority 3 ⬇️
│   │       │
│   │       └─ Network/Server Error
│   │          └─► FALLBACK to Priority 3 ⬇️
│
├─► STEP 5: Try Priority 3 - Z.AI (GLM-4.6)
│   ├─ Build Request:
│   │  ├─ URL: https://api.z.ai/api/coding/paas/v4/chat/completions
│   │  ├─ Format: OpenAI-compatible
│   │  ├─ Headers:
│   │  │  ├─ Authorization: Bearer {api_key}
│   │  │  └─ Content-Type: application/json
│   │  └─ Body: {model: glm-4.6, messages: [...]}
│   │
│   ├─ Send Request
│   │
│   ├─► SUCCESS? (HTTP 200)
│   │   ├─ YES ──► Convert OpenAI format to Anthropic format
│   │   │         └─► Return Response ──► END ✅
│   │   │
│   │   └─ NO ──► Check Error Type
│   │       │
│   │       ├─ 400 Bad Request
│   │       │  ├─ Check: "Unknown Model" error?
│   │       │  └─► ALL PROVIDERS FAILED ⬇️
│   │       │
│   │       ├─ 401 Unauthorized
│   │       │  └─► ALL PROVIDERS FAILED ⬇️
│   │       │
│   │       └─ Network/Server Error
│   │          └─► ALL PROVIDERS FAILED ⬇️
│
└─► STEP 6: ALL PROVIDERS FAILED ❌
    ├─ Log Error: "All 3 provider mappings failed"
    ├─ Collect Error Details:
    │  ├─ Anthropic: 429 rate_limit_error
    │  ├─ OpenRouter: {error_message}
    │  └─ Z.AI: {error_message}
    │
    └─► Return Error Response:
        {
          "error": {
            "type": "error",
            "message": "All 3 provider mappings failed for model: claude-sonnet-4.5"
          }
        }
        HTTP Status: 502 Bad Gateway
```

## Model-Specific Fallback Chains

### Claude Sonnet 4.5
```
claude-sonnet-4.5
├─ Priority 1: anthropic → claude-sonnet-4-20250514
├─ Priority 2: openrouter → anthropic/claude-sonnet-4-20250514
└─ Priority 3: zai → glm-4.6 (different model, cost fallback)
```

### GLM-4.6 (Z.AI Direct)
```
glm-4.6
└─ Priority 1: zai → glm-4.6
   └─ No fallbacks configured
```

### GLM-4.5-air (Z.AI Budget)
```
glm-4.5-air
└─ Priority 1: zai → glm-4.5-air
   └─ No fallbacks configured
```

## Error Handling Matrix

| Error Type | HTTP Code | Provider | Action |
|------------|-----------|----------|--------|
| Rate Limit | 429 | Anthropic | Fallback to OpenRouter |
| Unauthorized | 401 | Anthropic | Refresh OAuth → Retry → Fallback |
| Unauthorized | 401 | OpenRouter | Fallback to Z.AI |
| Payment Required | 402 | OpenRouter | Fallback to Z.AI |
| Unknown Model | 400 | Z.AI | Return error (no fallback) |
| Server Error | 500/502/503 | Any | Fallback to next priority |
| Network Timeout | - | Any | Fallback to next priority |
| Connection Failed | - | Any | Fallback to next priority |

## OAuth Token Refresh Flow

```
┌─────────────────────────────────────────────────────────────────────┐
│                    ANTHROPIC OAUTH FLOW                              │
└─────────────────────────────────────────────────────────────────────┘

Request with OAuth Token
│
├─► Check Token Store
│   ├─ Token found? YES
│   │  └─► Check token.needs_refresh()
│   │      ├─ Expired or <5min remaining? YES
│   │      │  ├─► Call refresh_token()
│   │      │  │   ├─ POST https://api.anthropic.com/v1/oauth/token
│   │      │  │   ├─ Body: {grant_type: "refresh_token", refresh_token: ...}
│   │      │  │   │
│   │      │  │   ├─► SUCCESS?
│   │      │  │   │   ├─ YES: Update token store
│   │      │  │   │   │      └─► Use new access_token
│   │      │  │   │   │
│   │      │  │   │   └─ NO: Return error
│   │      │  │   │         └─► Fallback to next provider
│   │      │  │   │
│   │      │  └─ Token still valid
│   │      │     └─► Use existing access_token
│   │      │
│   │      └─ Fresh token
│   │         └─► Use existing access_token
│   │
│   └─ Token NOT found
│      └─► Return error: "OAuth provider configured but no token found"
│
└─► Send request with Authorization: Bearer {access_token}
```

## Policy Engine Decision Tree

```
┌─────────────────────────────────────────────────────────────────────┐
│                    POLICY ENGINE ANALYSIS                            │
└─────────────────────────────────────────────────────────────────────┘

Analyze Request
│
├─► Determine Task Complexity
│   ├─ Input tokens < 2K & simple tools
│   │  └─► Complexity: Simple
│   │      └─► Model Pool: ["glm-4.5-air", "deepseek-chat", "gemini-flash"]
│   │
│   ├─ Input tokens 2K-20K & moderate tools
│   │  └─► Complexity: Moderate
│   │      └─► Model Pool: ["glm-4.6", "claude-sonnet-4.5", "deepseek-coder"]
│   │
│   └─ Input tokens >20K OR complex tools
│      └─► Complexity: Complex
│          └─► Model Pool: ["claude-sonnet-4.5", "claude-opus-4", "kimi-k1.5"]
│
├─► Assess Risk Level
│   ├─ No sensitive data, read-only
│   │  └─► Risk: Low (multiplier: 1.0)
│   │
│   ├─ Some data access, moderate changes
│   │  └─► Risk: Medium (multiplier: 0.9)
│   │
│   └─ Sensitive data OR critical changes
│      └─► Risk: High (multiplier: 0.8)
│
├─► Calculate Provider Scores
│   ├─ For each provider in model pool:
│   │  │
│   │  ├─ Capability Score (60%)
│   │  │  └─ Match required capabilities with provider capabilities
│   │  │
│   │  ├─ Cost Score (20%)
│   │  │  └─ cost_score = 1.0 / (1.0 + cost_per_token)
│   │  │
│   │  ├─ Risk Score (10%)
│   │  │  └─ risk_score = provider.trust_level * risk_multiplier
│   │  │
│   │  ├─ Complexity Score (10%)
│   │  │  └─ complexity_score = provider.max_context / required_context
│   │  │
│   │  └─► Total Score = Σ(weight × score)
│   │
│   └─► Select Highest Scoring Provider
│
└─► Return Provider Selection
    ├─ Provider: anthropic
    ├─ Model: claude-sonnet-4-20250514
    ├─ Score: 0.58
    ├─ Cost: $0.45
    └─ Rationale: "Selected anthropic/claude-3.5-sonnet (score: 0.58, cost: $0.4566,
                   capabilities: ["code", "reasoning", "writing", "data_analysis"])
                   for Complex task with High risk"
```

## Provider Configuration Summary

### Anthropic Native
```yaml
Provider: anthropic
Type: anthropic-compatible
Auth: OAuth Bearer Token
Base URL: https://api.anthropic.com
Models:
  - claude-sonnet-4-20250514
  - claude-opus-4-20250514
  - claude-haiku-4-20250514
Features:
  - OAuth auto-refresh
  - Streaming support
  - Token counting endpoint
Pricing: $3/1M input, $15/1M output (Pro subscription)
Trust Level: Full
```

### OpenRouter
```yaml
Provider: openrouter
Type: anthropic-compatible
Auth: API Key (x-api-key)
Base URL: https://openrouter.ai/api
Models:
  - anthropic/claude-sonnet-4-20250514
  - anthropic/claude-3.5-sonnet
  - anthropic/claude-opus-4
  - (332 other models)
Features:
  - Multi-model proxy
  - Dynamic pricing
  - Usage tracking
Custom Headers:
  - HTTP-Referer
  - X-Title
Pricing: Variable per model
Trust Level: High
```

### Z.AI (GLM Coding Plan)
```yaml
Provider: zai
Type: openai-compatible
Auth: API Key (Bearer token)
Base URL: https://api.z.ai/api/coding/paas/v4
Models:
  - glm-4.6 (flagship)
  - glm-4.5-air (budget)
Features:
  - Coding-optimized
  - Fast response
  - Chinese-native
Endpoint: /chat/completions (OpenAI format)
Pricing: Free tier available
Trust Level: Medium
```

## Monitoring and Logging

### Request Lifecycle Logs
```
INFO  Received request for model: claude-sonnet-4-5-20250929
INFO  🎯 Routed to: claude-sonnet-4.5 (route_type: Default)
INFO  🎯 Policy: claude-sonnet-4.5 → anthropic:claude-sonnet-4.5
      (cost: $0.45, rationale: Selected anthropic/... for Complex task with High risk)
INFO  📋 Found 3 provider mappings for model: claude-sonnet-4.5
INFO  🎯 Using provider from policy engine: anthropic
INFO  🔄 Trying mapping 1/1: provider=anthropic, actual_model=claude-sonnet-4-20250514

# Success Case:
INFO  ✅ Request succeeded with provider: anthropic, response model: claude-sonnet-4-5-20250929

# Failure Case:
WARN  ⚠️ Provider anthropic failed: Provider API error: 429 - rate_limit_error
INFO  🔄 Trying mapping 2/3: provider=openrouter, actual_model=anthropic/claude-sonnet-4-20250514
INFO  ✅ Request succeeded with provider: openrouter, response model: claude-sonnet-4-5-20250929

# All Failed Case:
ERROR ❌ All provider mappings failed for model: claude-sonnet-4.5
```

### ML Logging (Training Data Collection)
```yaml
Log Directory: ml-logs/
Sampling Rate: 100%
Captured Data:
  - Request metadata (model, tokens, complexity)
  - Provider routing decisions
  - Success/failure outcomes
  - Response times
  - Cost calculations
Purpose: Train future routing AI model
```

## Performance Characteristics

### Latency by Provider
```
Anthropic:   ~2-5 seconds  (OAuth + US East)
OpenRouter:  ~3-7 seconds  (Proxy overhead + routing)
Z.AI:        ~1-3 seconds  (Chinese CDN, coding-optimized)
```

### Success Rates (Typical)
```
Anthropic:   95% (rate limits during peak)
OpenRouter:  98% (high availability, multi-region)
Z.AI:        90% (occasional timeout, model availability)
```

### Cost Comparison (per 1M tokens)
```
Anthropic:   $3 input / $15 output (subscription)
OpenRouter:  $3 input / $15 output (pass-through)
Z.AI:        Free tier / Pay-as-you-go
```

## Failover Scenarios

### Scenario 1: Anthropic Rate Limit
```
Request → Anthropic (429) → OpenRouter (200) → Success ✅
Total Time: ~5s (2s attempt + 3s success)
Cost: OpenRouter pricing
```

### Scenario 2: OpenRouter Down
```
Request → Anthropic (200) → Success ✅
Total Time: ~3s
Cost: Anthropic subscription
```

### Scenario 3: All Claude Models Unavailable
```
Request → Anthropic (503) → OpenRouter (503) → Z.AI (200) → Success ✅
Total Time: ~8s (2s + 3s failed + 2s success)
Cost: Z.AI pricing
Note: Different model (GLM-4.6) used as final fallback
```

### Scenario 4: Complete Failure
```
Request → Anthropic (429) → OpenRouter (402) → Z.AI (401) → Error ❌
Total Time: ~7s
Response: 502 "All 3 provider mappings failed"
```

## Future Enhancements

### Planned Features
1. **Circuit Breaker**: Temporarily skip providers with high failure rates
2. **Health Checks**: Periodic provider availability testing
3. **Smart Caching**: Cache successful responses to reduce API calls
4. **Load Balancing**: Distribute requests across multiple providers
5. **Cost Optimization**: Real-time cost comparison before routing
6. **ML-Based Routing**: Use training data to predict optimal provider

### Configuration Evolution
- Dynamic provider weights based on success rates
- Time-of-day routing (peak vs off-peak)
- User-specific routing preferences
- Model capability auto-discovery

---

**Last Updated**: 2025-12-05
**Server Version**: v0.6.3
**Configuration**: `config/policy-production.toml`
