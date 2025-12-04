# Policy Engine Usage Guide

Complete guide for using the production policy configuration with Z.AI, Cerebras, Anthropic, and OpenRouter.

---

## Quick Start

### 1. Copy Policy to Your Config

```bash
# Add policy configuration to your main config.toml
cat config/policy-production.toml >> ~/.claude-code-mux/config.toml
```

### 2. Verify Configuration

```bash
# Check that policy engine initializes
ccm start
# Look for: "🎯 Policy engine enabled with X provider configs"
```

### 3. Test Routing

```bash
# Simple request (should route to Z.AI GLM-4.5-Air)
curl -X POST http://localhost:3456/v1/messages \
  -H "Content-Type: application/json" \
  -d '{"model":"glm-4.6","messages":[{"role":"user","content":"Hello"}],"max_tokens":100}'

# Check logs for policy decision
# Look for: "🎯 Policy: ... → zai:glm-4.5-air (cost: $0.0001)"
```

---

## How Routing Works

### Decision Flow

```
1. Legacy Router selects model name
   └─> "glm-4.6" or "claude-3.5-sonnet" etc.

2. Policy Engine evaluates request
   ├─ Complexity: Simple/Moderate/Complex
   ├─ Cost: Estimate with depletion penalties
   └─ Risk: Low/Medium/High

3. Score all providers
   Score = 0.5×cost + 0.3×complexity + 0.2×risk

4. Select best provider with available quota
   └─> Provider + Model + Estimated Cost

5. Execute request with selected provider
   └─> Record usage for quota tracking
```

### Example Routing Decisions

#### Simple Task (20 tokens in, 50 tokens out)

**Request**: "What is 2+2?"

**Policy Analysis**:
- Complexity: Simple (short, no tools)
- Risk: Low (no shell commands)
- Estimated tokens: 70

**Candidates**:
| Provider | Model | Cost | Complexity Match | Risk OK | Score |
|----------|-------|------|------------------|---------|-------|
| Z.AI | glm-4.5-air | $0.00014 | 1.0 (perfect) | ✅ | 0.95 |
| Cerebras | glm-4.6 | $0.00070 | 0.7 (wasteful) | ✅ | 0.75 |
| Anthropic | claude-3.5-sonnet | $0.00135 | 0.5 (overpowered) | ✅ | 0.60 |

**Winner**: Z.AI glm-4.5-air ($0.00014)

---

#### Moderate Task (5K tokens in, 2K tokens out)

**Request**: "Refactor this JavaScript function to use async/await"

**Policy Analysis**:
- Complexity: Moderate (code, single file)
- Risk: Low
- Estimated tokens: 7K

**Candidates**:
| Provider | Model | Cost | Complexity Match | Risk OK | Score |
|----------|-------|------|------------------|---------|-------|
| Z.AI | glm-4.6 | $0.00027 | 1.0 (perfect) | ✅ | 0.92 |
| Cerebras | glm-4.6 | $0.00045 | 1.0 (perfect) | ✅ | 0.85 |
| Anthropic | claude-3.5-sonnet | $0.0450 | 1.0 (perfect) | ✅ | 0.50 |

**Winner**: Z.AI glm-4.6 ($0.00027)

---

#### Complex Task (50K tokens in, 10K tokens out)

**Request**: "Design a microservices architecture for an e-commerce platform. Include API design, database schema, and deployment strategy."

**Policy Analysis**:
- Complexity: Complex (planning keywords, long context)
- Risk: Low
- Estimated tokens: 60K

**Candidates**:
| Provider | Model | Cost | Complexity Match | Risk OK | Score |
|----------|-------|------|------------------|---------|-------|
| Anthropic | claude-3.5-sonnet | $0.30 | 1.0 (perfect) | ✅ | 0.85 |
| OpenRouter | gpt-4.5-turbo | $0.40 | 1.0 (perfect) | ✅ | 0.75 |
| Z.AI | glm-4.6 | $0.0018 | 0.5 (underpowered) | ✅ | 0.55 |

**Winner**: Anthropic claude-3.5-sonnet ($0.30)

---

#### High-Risk Task (10K tokens in, 5K tokens out)

**Request**: "Execute this bash script to deploy the application: ..." (shell tool detected)

**Policy Analysis**:
- Complexity: Moderate
- Risk: High (shell commands detected)
- Estimated tokens: 15K

**Candidates**:
| Provider | Model | Cost | Risk OK | Score |
|----------|-------|------|---------|-------|
| Anthropic | claude-3.5-sonnet | $0.105 | ✅ Full trust | 0.90 |
| Z.AI | glm-4.6 | $0.0006 | ❌ Restricted | 0.0 (blocked) |
| Cerebras | glm-4.6 | $0.0012 | ❌ Restricted | 0.0 (blocked) |
| OpenRouter | gpt-4.5-turbo | $0.125 | ❌ Restricted | 0.0 (blocked) |

**Winner**: Anthropic claude-3.5-sonnet ($0.105) - **ONLY OPTION**

---

## Cost Depletion Behavior

### How Depletion Penalties Work

As you approach quota limits, effective cost increases to discourage exhausting subscriptions:

```
Effective Cost = Base Cost × Penalty
Penalty = 1 / (1 - usage_fraction + 0.01)
```

### Example: Z.AI GLM-4.6 Throughout the Day

**Quota**: 5M tokens per 5-hour window

| Usage | Tokens Used | Penalty | Effective Cost (10K req) |
|-------|-------------|---------|--------------------------|
| Start | 0 | 1.0× | $0.0006 |
| 25% | 1.25M | 1.33× | $0.0008 |
| 50% | 2.5M | 2.0× | $0.0012 |
| 75% | 3.75M | 4.0× | $0.0024 |
| 90% | 4.5M | 10.0× | $0.0060 |
| 95% | 4.75M | 20.0× | $0.0120 |

**Routing Change**: At 90% usage, Z.AI becomes more expensive than Cerebras ($0.0012), so the router switches to Cerebras for new requests.

---

## Provider Selection Strategy

### Cost Tiers (for 10K token request)

#### Ultra-Cheap Tier (<$0.001)
- Z.AI glm-4.5-air: $0.0003
- DeepSeek Chat: $0.0014
- Gemini Flash: $0.0011

**Use for**: Simple queries, high-volume operations, testing

---

#### Cheap Tier ($0.001-$0.01)
- Z.AI glm-4.6: $0.0006
- Cerebras glm-4.6: $0.0012
- GPT-4o-mini: $0.0021

**Use for**: Moderate coding tasks, refactoring, documentation

---

#### Premium Tier ($0.01-$0.10)
- Claude 3.5 Haiku: $0.020
- Claude 3.5 Sonnet: $0.060
- Gemini Pro 1.5: $0.025

**Use for**: Complex reasoning, architecture design, code review

---

#### Enterprise Tier ($0.10+)
- Claude Opus 4: $0.450
- GPT-4.5 Turbo: $0.200
- Kimi K1.5: $0.100

**Use for**: Critical decisions, long-context analysis (Kimi/Gemini), production code generation

---

## Budget Control

### Per-Request Budget Override

```bash
# Limit this request to $0.05 max
curl -X POST http://localhost:3456/v1/messages \
  -H "Content-Type: application/json" \
  -H "X-Max-Cost: 0.05" \
  -d '{"model":"claude-3.5-sonnet","messages":[...],"max_tokens":1000}'
```

If no provider can serve the request within budget, you'll get an error.

### Global Budget Configuration

Edit `policy.cost.max_cost_per_request` in your config:

```toml
[policy.cost]
max_cost_per_request = 0.20  # Reject requests over $0.20
```

---

## Quota Management

### Viewing Current Usage

```bash
# Check logs for usage tracking
tail -f ~/.claude-code-mux/logs/ccm.log | grep "📊 Recorded usage"
```

**Example output**:
```
📊 Recorded usage: zai:glm-4.6 - 1234 tokens (in: 800, out: 434)
```

### Reset Periods

| Provider | Reset Period | Quota |
|----------|--------------|-------|
| Z.AI | Every 5 hours | 5M tokens |
| Cerebras | Daily (midnight UTC) | 100M tokens |
| Anthropic | Every 5 hours | 10M tokens |
| OpenRouter | N/A (pay-as-you-go) | No hard cap |

### Handling Quota Exhaustion

**Automatic Failover**:
1. Z.AI quota exhausted at 4:30 PM
2. Policy switches to Cerebras (next cheapest)
3. Cerebras serves requests until 5:00 PM
4. Z.AI quota resets at 5:00 PM
5. Policy switches back to Z.AI

---

## Tuning the Policy

### Prioritize Cost Over Quality

```toml
[policy.cost]
cost_weight = 0.7  # Increase from 0.5

[policy.complexity]
complexity_weight = 0.2  # Decrease from 0.3
```

**Effect**: Router will choose cheaper models even if they're not perfectly matched to task complexity.

---

### Prioritize Quality Over Cost

```toml
[policy.cost]
cost_weight = 0.2  # Decrease from 0.5

[policy.complexity]
complexity_weight = 0.6  # Increase from 0.3
```

**Effect**: Router will choose the best model for the task, even if it's more expensive.

---

### Increase Security Restrictions

```toml
[policy.risk]
risk_weight = 0.4  # Increase from 0.2

# Only allow Anthropic for any tools
medium_risk_allowed = ["anthropic"]
```

**Effect**: Any request with tools will only use Anthropic (Full trust), even basic tools.

---

## Advanced Scenarios

### Long Context Routing

For requests with >100K tokens, the policy automatically considers context limits:

**Available Models**:
- Gemini Pro 1.5: 2M context ($1.25/M in)
- Kimi K1.5: 1M context ($2.00/M in)
- Anthropic Sonnet: 200K context ($3.00/M in)

**Router Decision**:
- 50K context → Anthropic Sonnet (cheaper, sufficient)
- 500K context → Gemini Pro 1.5 (only option with capacity)
- 1.5M context → Gemini Pro 1.5 (only option)

---

### Thinking/Reasoning Mode

When `thinking.type = "enabled"` is in the request:

**Blocked Models**:
- ❌ Venice GLM-4.6 (requires_thinking = false)

**Preferred Models**:
- ✅ DeepSeek Reasoner (optimized for reasoning)
- ✅ Claude models (support thinking)
- ✅ GPT-4.5 (supports reasoning)

---

### Development vs Production

**Development Config** (max experimentation):
```toml
[policy.cost]
max_cost_per_request = 1.00  # Allow expensive requests
cost_weight = 0.3

[policy.complexity]
complexity_weight = 0.5  # Prioritize quality
```

**Production Config** (cost-optimized):
```toml
[policy.cost]
max_cost_per_request = 0.10  # Strict budget
cost_weight = 0.7

[policy.complexity]
complexity_weight = 0.2  # Accept some quality trade-off
```

---

## Troubleshooting

### Policy Not Activating

**Check logs for**:
```
📍 Policy engine disabled, using legacy routing
```

**Fix**: Ensure `policy.enabled = true` in config.toml

---

### All Requests Failing

**Error**: "No valid candidates for Complex task with High risk"

**Cause**: No providers meet risk requirements

**Fix**: Add more providers to `high_risk_allowed`:
```toml
high_risk_allowed = ["anthropic", "openrouter"]
```

---

### Unexpected Provider Selection

**Enable detailed logging**:
```toml
[server]
log_level = "debug"
```

**Check decision rationale**:
```
🎯 Policy: glm-4.6 → zai:glm-4.6 (cost: $0.0006, rationale: Selected zai/glm-4.6 (score: 0.92, cost: $0.0006) for Moderate task with Low risk)
```

---

### Quota Exhaustion Issues

**Symptoms**: Requests failing after heavy usage

**Check usage**:
```bash
grep "Recorded usage" ~/.claude-code-mux/logs/ccm.log | tail -20
```

**Solutions**:
1. Increase `hard_cap_tokens` if limits are too conservative
2. Add more fallback providers
3. Reduce `max_cost_per_request` to prevent expensive quota burns

---

## Cost Monitoring

### Daily Cost Estimation

**Track usage per provider**:
```bash
# Count requests per provider today
grep "$(date +%Y-%m-%d)" ~/.claude-code-mux/logs/ccm.log | \
  grep "✅ Request succeeded" | \
  awk '{print $NF}' | sort | uniq -c
```

**Calculate approximate costs**:
- Count tokens from usage logs
- Multiply by provider rates
- Sum across all providers

---

## Best Practices

### 1. Start Conservative

Begin with default weights and tight budgets:
```toml
max_cost_per_request = 0.10
cost_weight = 0.5
```

Monitor for a week, then adjust based on actual needs.

---

### 2. Set Up Alerts

Monitor logs for:
- Quota exhaustion warnings
- High-cost requests (>$0.50)
- Policy failures

---

### 3. Review Usage Weekly

Check which providers are being used most:
```bash
grep "Policy:" ~/.claude-code-mux/logs/ccm.log | \
  grep "$(date -d '7 days ago' +%Y-%m-%d)" | \
  awk -F'→' '{print $2}' | awk '{print $1}' | sort | uniq -c
```

Adjust provider configs if one provider is consistently exhausted.

---

### 4. Keep Fallbacks

Always have at least 2 providers per complexity tier:
- Simple: Z.AI + DeepSeek
- Moderate: Z.AI + Cerebras + Claude
- Complex: Claude + GPT + Kimi

---

## Migration from Legacy Routing

### Phase 1: Parallel Operation (Week 1)

```toml
[policy]
enabled = false  # Policy evaluates but doesn't control routing
```

Monitor logs to compare legacy vs policy decisions.

---

### Phase 2: Gradual Rollout (Week 2-3)

```toml
[policy]
enabled = true
cost_weight = 0.3  # Conservative cost optimization
```

Enable policy with low cost priority. Monitor costs and quality.

---

### Phase 3: Full Optimization (Week 4+)

```toml
[policy]
enabled = true
cost_weight = 0.5  # Production cost optimization
```

Tune weights based on observed behavior.

---

## Summary

**Policy Engine Advantages**:
- ✅ 30-60% cost reduction on typical workloads
- ✅ Automatic failover when quotas exhausted
- ✅ Security isolation for high-risk operations
- ✅ Intelligent quality vs cost trade-offs
- ✅ Zero code changes required

**When to Use Legacy Routing**:
- Testing new providers
- Debugging routing issues
- Overriding policy for specific workflows

For most production workloads, the policy engine will optimize costs while maintaining quality automatically!
