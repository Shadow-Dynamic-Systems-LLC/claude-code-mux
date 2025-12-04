# State-of-the-Art Models Reference

Last Updated: 2025-12-04

This document tracks the current SOTA models available through our providers. Update this when new model versions are released.

## Anthropic (Direct OAuth)

### Claude 4.5 Series (Current SOTA)
- `claude-sonnet-4.5` - Latest flagship model, best for complex reasoning
- `claude-opus-4.5` - Most capable model, highest quality
- `claude-haiku-4.5` - Fast and efficient, good for simple tasks
- `claude-sonnet-4` - Previous generation

**Pricing** (via Claude Max subscription):
- Sonnet: $3/15 per 1M tokens (in/out)
- Opus: $5/25 per 1M tokens (in/out)
- Haiku: $1/5 per 1M tokens (in/out)

## OpenAI (via OpenRouter)

### GPT-5 Series (Current SOTA)
- `openai/gpt-5.1` - Latest flagship model
- `openai/gpt-5.1-chat` - Optimized for chat
- `openai/gpt-5.1-codex` - Specialized for coding
- `openai/gpt-5.1-codex-mini` - Lighter code model
- `openai/gpt-5-pro` - Professional tier
- `openai/gpt-5` - Base model
- `openai/gpt-5-mini` - Efficient variant

**Use Cases**:
- `gpt-5.1`: General purpose, most capable
- `gpt-5.1-codex`: Code generation, debugging, refactoring
- `gpt-5-mini`: Fast responses, lower cost

## Google (via OpenRouter)

### Gemini 3 Series (Current SOTA)
- `google/gemini-3-pro-preview` - Latest flagship (preview)

### Gemini 2.5 Series (Stable)
- `google/gemini-2.5-pro` - Professional tier
- `google/gemini-2.5-pro-preview` - Preview version
- `google/gemini-2.5-flash` - Fast, efficient
- `google/gemini-2.5-flash-lite` - Lightweight variant

**Strengths**:
- Long context (up to 2M tokens)
- Strong vision and multimodal capabilities
- Excellent for design and UI work

## DeepSeek (via OpenRouter)

### V3 Series (Current SOTA)
- `deepseek/deepseek-v3.2` - Latest version
- `deepseek/deepseek-v3.2-speciale` - Specialized variant
- `deepseek/deepseek-v3.1-terminus` - Terminus version

**Strengths**:
- Excellent for coding tasks
- Very cost-effective
- Strong reasoning capabilities

## Meta Llama (via OpenRouter)

### Llama 4 Series (Current SOTA)
- `meta-llama/llama-4-maverick` - Flagship model
- `meta-llama/llama-4-scout` - Efficient variant

### Llama 3.3 Series (Stable)
- `meta-llama/llama-3.3-70b-instruct` - 70B parameter model

**Strengths**:
- Open source foundation
- Strong performance across tasks
- Good for coding and reasoning

## Moonshot (via OpenRouter)

### Kimi Series
- `moonshot/kimi-k1.5` - 1M token context window

**Strengths**:
- Extremely long context (1M tokens)
- Excellent for document analysis
- Strong Chinese language support

## Z.AI (Direct API)

### GLM Series
- `glm-4.6` - Latest version
- `glm-4.5-air` - Lightweight, very cheap

**Strengths**:
- Very low cost ($3/month subscription)
- High volume quota
- Good for bulk operations

## Cerebras (Direct API)

### Models
- `glm-4.6` - Z.AI GLM hosted on Cerebras
- `llama-3.3-70b` - Meta Llama hosted on Cerebras

**Strengths**:
- Ultra-fast inference (1M TPM)
- High daily quota (24M tokens)
- Good for high-throughput scenarios

---

## Update Process

When new models are released:

1. Check OpenRouter pricing cache: `openrouter-pricing.json`
2. Search for new model series:
   ```bash
   cat openrouter-pricing.json | jq -r '.[] | select(.id | contains("gpt-6") or contains("claude-5")) | "\(.id) | \(.name)"'
   ```
3. Update this document
4. Update provider model lists in `config/policy-production.toml`
5. Update policy provider configs with new pricing/capabilities
6. Test routing with new models
7. Commit changes with version bump

## Versioning

Follow semantic versioning:
- **Major**: New model generation (GPT-5 → GPT-6, Claude 4 → Claude 5)
- **Minor**: New variants within generation (GPT-5.1, GPT-5.2)
- **Patch**: Minor updates, pricing changes, bug fixes
