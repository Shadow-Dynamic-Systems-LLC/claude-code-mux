# Classifier Integration Design

This document outlines the architecture for integrating a local AI classifier for task analysis in claude-code-mux.

## Overview

**Goal:** Automate complexity/risk/capability detection with a local lightweight model

**Constraints:**
- Local deployment (no external API calls)
- <150ms latency overhead per request
- JSON output format
- Conditional invocation (heuristics first, classifier for edge cases)

## Architecture

### 1. Classifier Model

**Options:**
- **DistilBERT** (66M params, ~50ms inference)
- **TinyBERT** (14M params, ~20ms inference)
- **Custom LSTM** (5M params, ~10ms inference)

**Training Data:**
- Historical request metadata from usage logs
- Manual annotations for ground truth labels
- Synthetic examples for edge cases

**Output Format:**
```json
{
  "complexity": "Moderate",
  "risk": "Low",
  "capabilities": ["code", "writing"],
  "confidence": {
    "complexity": 0.92,
    "risk": 0.88,
    "capabilities": 0.85
  }
}
```

### 2. Invocation Strategy

**Heuristics First:**
```rust
fn analyze_request(ctx: &mut RequestContext) {
    // Run fast heuristics
    let heuristic_confidence = ctx.detect_with_heuristics();

    // Invoke classifier only if low confidence
    if heuristic_confidence < 0.7 {
        let classifier_result = classifier.classify(&ctx.request);
        ctx.apply_classifier_result(classifier_result);
    }
}
```

**Confidence Thresholds:**
- High confidence (>0.8): Use heuristic result
- Medium confidence (0.5-0.8): Use classifier
- Low confidence (<0.5): Use conservative defaults + manual review flag

### 3. Model Integration

**Rust Bindings:**
- **tract** - Pure Rust ONNX runtime
- **tch-rs** - PyTorch bindings for Rust

**Model Loading:**
```rust
use tract_onnx::prelude::*;

pub struct TaskClassifier {
    model: SimplePlan<TypedFact, Box<dyn TypedOp>, tract_onnx::prelude::Graph<TypedFact, Box<dyn TypedOp>>>,
    tokenizer: tokenizers::Tokenizer,
}

impl TaskClassifier {
    pub fn load(model_path: &Path) -> Result<Self> {
        let model = tract_onnx::onnx()
            .model_for_path(model_path)?
            .into_optimized()?
            .into_runnable()?;

        let tokenizer = tokenizers::Tokenizer::from_file("tokenizer.json")?;

        Ok(Self { model, tokenizer })
    }

    pub fn classify(&self, request: &AnthropicRequest) -> ClassifierResult {
        // Extract text
        let text = extract_text(request);

        // Tokenize
        let tokens = self.tokenizer.encode(text, false)?;

        // Run model
        let output = self.model.run(tvec!(tokens.into()))?;

        // Parse output
        ClassifierResult::from_tensor(output)
    }
}
```

### 4. Performance Optimization

**Caching:**
- Cache classifier results per request hash
- TTL: 1 hour for similar requests
- Size limit: 1000 entries
- Eviction policy: LRU (Least Recently Used)

**Batch Processing:**
- Queue requests during high load
- Batch classify up to 32 requests
- Reduce per-request overhead by ~40%

**Model Quantization:**
- INT8 quantization for 4× speedup
- Acceptable accuracy loss: <2%
- Dynamic quantization at runtime

### 5. Monitoring

**Metrics:**
- Classifier invocation rate (% of requests)
- Confidence distribution (histogram)
- Override frequency (manual corrections)
- Latency percentiles (p50, p95, p99)
- Cache hit rate

**Logging:**
```rust
tracing::debug!(
    "🤖 Classifier: complexity={}, risk={}, caps={:?} (confidence: {:.2})",
    result.complexity,
    result.risk,
    result.capabilities,
    result.confidence.overall()
);
```

### 6. Training Pipeline

**Data Collection:**
- Log all requests with heuristic+classifier results
- Capture manual overrides from admin UI
- Store in SQLite for training dataset
- Periodic export to training format

**Model Training:**
- Weekly retraining with new data
- Validation set: 20% held-out data
- Target metrics: >90% accuracy, <5% false positive rate
- Cross-validation for robustness

**Deployment:**
- Blue-green deployment for model updates
- A/B testing: 10% traffic on new model
- Rollback on accuracy regression
- Gradual rollout over 7 days

## Implementation Phases

### Phase 1: Model Training (2 weeks)
- Collect training data from heuristics (1000+ samples)
- Train initial classifier model
- Validate accuracy on test set (>90% target)
- Benchmark inference latency (<150ms target)

### Phase 2: Integration (1 week)
- Implement Rust bindings with tract
- Add conditional invocation logic
- Implement caching layer with LRU eviction
- Unit tests for classifier integration

### Phase 3: Testing (1 week)
- Load testing (<150ms p95 target)
- Accuracy validation (>90% vs manual annotations)
- Edge case testing (malformed requests, long context)
- Memory leak and resource exhaustion testing

### Phase 4: Deployment (1 week)
- Deploy to staging environment
- A/B testing (10% traffic)
- Monitor metrics and accuracy
- Production rollout

## Success Criteria

- Latency: <150ms per request (p95)
- Accuracy: >90% vs manual annotations
- Coverage: >95% of requests use classifier (not fallback)
- Uptime: 99.9% classifier availability
- Cache hit rate: >60%
- Memory usage: <500MB

## Integration Points

### RequestContext Integration

```rust
impl RequestContext {
    pub fn from_request(req: AnthropicRequest) -> Self {
        let token_estimate = Self::estimate_tokens(&req);

        // Run heuristic detection first
        let (task_complexity, complexity_confidence) = Self::classify_complexity_with_confidence(&req, token_estimate);
        let (risk_level, risk_confidence) = Self::assess_risk_with_confidence(&req);
        let (capabilities, capability_confidence) = Self::detect_capabilities_with_confidence(&req, token_estimate);

        let overall_confidence = (complexity_confidence + risk_confidence + capability_confidence) / 3.0;

        // Use classifier if low confidence
        if overall_confidence < 0.7 {
            if let Some(classifier) = get_classifier() {
                let result = classifier.classify(&req);

                // Override with classifier results if more confident
                if result.confidence.overall() > overall_confidence {
                    task_complexity = result.complexity;
                    risk_level = result.risk;
                    capabilities = result.capabilities;
                }
            }
        }

        Self {
            request: req,
            token_estimate,
            task_complexity,
            risk_level,
            capabilities,
            // ... rest of fields
        }
    }
}
```

### Configuration

```toml
[classifier]
# Enable local classifier
enabled = false

# Model path (ONNX format)
model_path = "models/task_classifier.onnx"

# Tokenizer path
tokenizer_path = "models/tokenizer.json"

# Confidence threshold for invocation
confidence_threshold = 0.7

# Cache settings
cache_ttl_seconds = 3600
cache_max_entries = 1000

# Batch settings
batch_size = 32
batch_timeout_ms = 100
```

## Open Questions

1. **Model Architecture**: Which model architecture provides best speed/accuracy tradeoff?
   - DistilBERT: Good accuracy, moderate speed
   - TinyBERT: Faster, slightly lower accuracy
   - Custom LSTM: Fastest, requires more training data

2. **Process Isolation**: Should classifier run in separate process or in-process?
   - In-process: Lower latency, shared memory
   - Separate process: Better isolation, easier updates

3. **Model Updates**: How to handle model updates without service restart?
   - Hot-reload: Complex but zero downtime
   - Blue-green: Simpler, requires temporary double memory

4. **Multi-Model Support**: Should we support multiple classifier models for different request types?
   - Specialized models for code vs design vs long-context
   - Single general-purpose model (simpler)

5. **Training Frequency**: Weekly vs continuous learning?
   - Weekly: Simpler, less resource intensive
   - Continuous: Better adaptation, more complex pipeline

6. **Fallback Strategy**: What to do when classifier fails or is unavailable?
   - Use heuristics with warning flag
   - Queue requests for retry
   - Return error to client

## Future Enhancements

1. **Multi-Language Support**: Train separate models for different programming languages
2. **User Feedback Loop**: Allow users to provide feedback on routing decisions
3. **Active Learning**: Prioritize uncertain samples for manual annotation
4. **Model Compression**: Further reduce model size with pruning and distillation
5. **GPU Acceleration**: Optional GPU support for higher throughput
6. **Federated Learning**: Learn from multiple deployment instances while preserving privacy
