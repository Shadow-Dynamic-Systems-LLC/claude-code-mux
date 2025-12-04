# Logging System Design for ML Training Data

## Current State Audit

### Existing Infrastructure
- **Framework**: `tracing` + `tracing-subscriber`
- **Output**: Console only (stdout/stderr)
- **Format**: Human-readable text
- **Level**: Configurable via `RUST_LOG` environment variable

### Current Logging Points
1. **Policy Decision** (src/server/mod.rs:676):
   ```rust
   info!("🎯 Policy: {} → {}:{} (cost: ${:.4}, rationale: {})", ...)
   ```

2. **Request Success** (src/server/mod.rs:564, 800):
   ```rust
   info!("✅ Request succeeded with provider: {}", ...)
   ```

3. **Request Failure** (src/server/mod.rs:585, 831):
   ```rust
   error!("❌ All provider mappings failed for model: {}", ...)
   ```

4. **Usage Recording** (src/server/mod.rs:806):
   ```rust
   policy.record_usage(&mapping.provider, &mapping.actual_model, total_tokens)
   ```

### What's Missing for ML Training
- ❌ Structured JSON logging
- ❌ File-based persistence
- ❌ Request/response body logging
- ❌ Timing metrics (latency, TTFT)
- ❌ Classification confidence scores
- ❌ Model override tracking (manual corrections)
- ❌ Complete context features (all detection inputs)
- ❌ Log rotation and archival
- ❌ Sampling strategies for high-volume scenarios

## Design Goals

### Primary Objectives
1. **ML Training Data Collection**: Capture all inputs and outputs for classifier training
2. **Success Rate Tracking**: Monitor model performance for cost optimization
3. **Debugging**: Rich context for troubleshooting routing decisions
4. **Compliance**: Audit trail for sensitive operations
5. **Performance**: <5ms overhead per request

### Non-Goals (Out of Scope)
- Real-time log streaming (use existing `tracing` for ops monitoring)
- Full request/response body storage (PII concerns, storage costs)
- Distributed tracing (single-instance for now)

## Architecture

### Two-Tier Logging System

```
┌─────────────────────────────────────────────────────────┐
│                    Application Layer                     │
│  ┌──────────────────┐         ┌──────────────────┐     │
│  │  Tracing (Ops)   │         │  ML Data Logger  │     │
│  │  - Console       │         │  - JSON Files    │     │
│  │  - Human-readable│         │  - Structured    │     │
│  │  - Real-time     │         │  - Async         │     │
│  └──────────────────┘         └──────────────────┘     │
└─────────────────────────────────────────────────────────┘
                    ↓                       ↓
        ┌───────────────────┐   ┌─────────────────────┐
        │   Stdout/Stderr   │   │   ~/.ccm/logs/      │
        │   (Systemd/Docker)│   │   - routing.jsonl   │
        └───────────────────┘   │   - errors.jsonl    │
                                │   - usage.jsonl     │
                                └─────────────────────┘
```

### Component 1: ML Data Logger

**Purpose**: Capture structured data for classifier training and success rate tracking

**Implementation**: New module `src/logging/ml_logger.rs`

```rust
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use tokio::fs::OpenOptions;
use tokio::io::AsyncWriteExt;

/// ML training event types
#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "event_type")]
pub enum MLEvent {
    RoutingDecision(RoutingDecisionEvent),
    RequestSuccess(RequestSuccessEvent),
    RequestFailure(RequestFailureEvent),
    ManualOverride(ManualOverrideEvent),
}

/// Routing decision with full context
#[derive(Debug, Serialize, Deserialize)]
pub struct RoutingDecisionEvent {
    pub timestamp: String,
    pub request_id: String,

    // Input features (for classifier training)
    pub input_features: InputFeatures,

    // Heuristic detection results
    pub heuristic_results: HeuristicResults,

    // Policy decision
    pub decision: PolicyDecisionData,

    // Scoring details
    pub candidate_scores: Vec<CandidateScore>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct InputFeatures {
    pub model_requested: String,
    pub message_count: usize,
    pub total_chars: usize,
    pub estimated_tokens: usize,
    pub requested_output_tokens: usize,
    pub has_system_prompt: bool,
    pub has_tools: bool,
    pub tool_count: usize,
    pub tool_names: Vec<String>,
    pub has_thinking: bool,
    pub temperature: f32,
    pub top_p: f32,

    // Text features for classifier
    pub text_sample: String,  // First 500 chars
    pub keyword_features: KeywordFeatures,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct KeywordFeatures {
    pub code_keywords: usize,
    pub design_keywords: usize,
    pub reasoning_keywords: usize,
    pub translation_keywords: usize,
    pub writing_keywords: usize,
    pub data_keywords: usize,
    pub has_code_blocks: bool,
    pub has_file_extensions: bool,
    pub language_codes: Vec<String>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct HeuristicResults {
    pub task_complexity: String,  // Simple/Moderate/Complex
    pub complexity_confidence: f64,
    pub risk_level: String,  // Low/Medium/High
    pub risk_confidence: f64,
    pub capabilities: Vec<String>,
    pub capability_confidence: f64,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct PolicyDecisionData {
    pub selected_provider: String,
    pub selected_model: String,
    pub estimated_cost: f64,
    pub matched_capabilities: Vec<String>,
    pub rationale: String,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct CandidateScore {
    pub provider: String,
    pub model: String,
    pub total_score: f64,
    pub cost_score: f64,
    pub complexity_score: f64,
    pub risk_score: f64,
    pub capability_score: f64,
    pub is_available: bool,
    pub rejection_reason: Option<String>,
}

/// Request success event
#[derive(Debug, Serialize, Deserialize)]
pub struct RequestSuccessEvent {
    pub timestamp: String,
    pub request_id: String,
    pub provider: String,
    pub model: String,
    pub input_tokens: u32,
    pub output_tokens: u32,
    pub total_tokens: u32,
    pub actual_cost: f64,
    pub latency_ms: u64,
    pub ttft_ms: Option<u64>,  // Time to first token (streaming)
}

/// Request failure event
#[derive(Debug, Serialize, Deserialize)]
pub struct RequestFailureEvent {
    pub timestamp: String,
    pub request_id: String,
    pub provider: String,
    pub model: String,
    pub error_type: String,
    pub error_message: String,
    pub retry_count: u32,
    pub fallback_used: bool,
}

/// Manual override event (from admin UI)
#[derive(Debug, Serialize, Deserialize)]
pub struct ManualOverrideEvent {
    pub timestamp: String,
    pub request_id: String,
    pub original_classification: HeuristicResults,
    pub corrected_classification: HeuristicResults,
    pub user_notes: Option<String>,
}

/// Async ML event logger
pub struct MLLogger {
    log_dir: PathBuf,
    enabled: bool,
}

impl MLLogger {
    pub fn new(log_dir: PathBuf, enabled: bool) -> Self {
        if enabled {
            // Create log directory if it doesn't exist
            std::fs::create_dir_all(&log_dir)
                .expect("Failed to create ML log directory");
        }
        Self { log_dir, enabled }
    }

    pub async fn log_event(&self, event: MLEvent) {
        if !self.enabled {
            return;
        }

        let filename = match &event {
            MLEvent::RoutingDecision(_) => "routing.jsonl",
            MLEvent::RequestSuccess(_) => "success.jsonl",
            MLEvent::RequestFailure(_) => "errors.jsonl",
            MLEvent::ManualOverride(_) => "overrides.jsonl",
        };

        let file_path = self.log_dir.join(filename);

        // Serialize to JSON line
        let json_line = match serde_json::to_string(&event) {
            Ok(json) => format!("{}\n", json),
            Err(e) => {
                tracing::error!("Failed to serialize ML event: {}", e);
                return;
            }
        };

        // Append to file asynchronously
        if let Err(e) = self.append_to_file(&file_path, &json_line).await {
            tracing::error!("Failed to write ML event to {}: {}", file_path.display(), e);
        }
    }

    async fn append_to_file(&self, path: &PathBuf, content: &str) -> std::io::Result<()> {
        let mut file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .await?;

        file.write_all(content.as_bytes()).await?;
        file.flush().await?;
        Ok(())
    }

    /// Get path to a specific log file
    pub fn log_file_path(&self, log_type: &str) -> PathBuf {
        self.log_dir.join(format!("{}.jsonl", log_type))
    }
}
```

### Component 2: Log Rotation

**Purpose**: Prevent unbounded disk usage, archive old logs

**Implementation**: `src/logging/rotation.rs`

```rust
use std::path::{Path, PathBuf};
use std::time::SystemTime;
use chrono::{DateTime, Utc};

pub struct LogRotator {
    log_dir: PathBuf,
    max_file_size_mb: u64,
    max_age_days: u64,
}

impl LogRotator {
    pub fn new(log_dir: PathBuf, max_file_size_mb: u64, max_age_days: u64) -> Self {
        Self {
            log_dir,
            max_file_size_mb,
            max_age_days,
        }
    }

    /// Rotate logs if needed (call periodically)
    pub async fn rotate_if_needed(&self) -> std::io::Result<()> {
        for entry in std::fs::read_dir(&self.log_dir)? {
            let entry = entry?;
            let path = entry.path();

            if !path.is_file() || path.extension() != Some(std::ffi::OsStr::new("jsonl")) {
                continue;
            }

            let metadata = entry.metadata()?;
            let file_size_mb = metadata.len() / (1024 * 1024);

            // Rotate if file is too large
            if file_size_mb >= self.max_file_size_mb {
                self.rotate_file(&path).await?;
            }

            // Archive if too old
            if let Ok(modified) = metadata.modified() {
                let age_days = SystemTime::now()
                    .duration_since(modified)
                    .map(|d| d.as_secs() / 86400)
                    .unwrap_or(0);

                if age_days >= self.max_age_days {
                    self.archive_file(&path).await?;
                }
            }
        }

        Ok(())
    }

    async fn rotate_file(&self, path: &Path) -> std::io::Result<()> {
        let timestamp = Utc::now().format("%Y%m%d_%H%M%S");
        let stem = path.file_stem().unwrap().to_str().unwrap();
        let new_name = format!("{}.{}.jsonl", stem, timestamp);
        let new_path = path.with_file_name(new_name);

        tokio::fs::rename(path, &new_path).await?;

        // Compress rotated file
        self.compress_file(&new_path).await?;

        tracing::info!("Rotated log file: {}", path.display());
        Ok(())
    }

    async fn compress_file(&self, path: &Path) -> std::io::Result<()> {
        use tokio::process::Command;

        let gz_path = path.with_extension("jsonl.gz");

        let status = Command::new("gzip")
            .arg(path)
            .status()
            .await?;

        if status.success() {
            tracing::info!("Compressed log file: {}", gz_path.display());
        }

        Ok(())
    }

    async fn archive_file(&self, path: &Path) -> std::io::Result<()> {
        let archive_dir = self.log_dir.join("archive");
        tokio::fs::create_dir_all(&archive_dir).await?;

        let filename = path.file_name().unwrap();
        let archive_path = archive_dir.join(filename);

        tokio::fs::rename(path, archive_path).await?;
        tracing::info!("Archived old log file: {}", path.display());

        Ok(())
    }
}
```

### Component 3: Request ID Generation

**Purpose**: Track requests across policy decision → execution → success/failure

**Implementation**: Add to `src/router/context.rs`

```rust
use uuid::Uuid;

impl RequestContext {
    pub fn from_request(req: AnthropicRequest) -> Self {
        let request_id = Uuid::new_v4().to_string();

        // ... existing detection logic ...

        Self {
            request_id,  // NEW
            request: req,
            // ... rest of fields
        }
    }
}
```

### Component 4: Configuration

**Add to CLI config** (`src/cli/mod.rs`):

```rust
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct LoggingConfig {
    /// Enable ML training data logging
    #[serde(default)]
    pub ml_logging_enabled: bool,

    /// Directory for ML logs
    #[serde(default = "default_ml_log_dir")]
    pub ml_log_dir: String,

    /// Log rotation settings
    #[serde(default)]
    pub rotation: LogRotationConfig,

    /// Sampling rate for high-volume scenarios (0.0-1.0)
    #[serde(default = "default_sampling_rate")]
    pub sampling_rate: f64,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct LogRotationConfig {
    #[serde(default = "default_max_file_size_mb")]
    pub max_file_size_mb: u64,

    #[serde(default = "default_max_age_days")]
    pub max_age_days: u64,

    #[serde(default = "default_rotation_interval_hours")]
    pub rotation_check_interval_hours: u64,
}

fn default_ml_log_dir() -> String {
    "~/.ccm/ml-logs".to_string()
}

fn default_sampling_rate() -> f64 {
    1.0  // Log 100% by default
}

fn default_max_file_size_mb() -> u64 {
    100  // 100MB per file
}

fn default_max_age_days() -> u64 {
    30  // Archive after 30 days
}

fn default_rotation_interval_hours() -> u64 {
    6  // Check every 6 hours
}
```

**Example config** (`config.toml`):

```toml
[logging]
ml_logging_enabled = true
ml_log_dir = "~/.ccm/ml-logs"
sampling_rate = 1.0  # Log all requests

[logging.rotation]
max_file_size_mb = 100
max_age_days = 30
rotation_check_interval_hours = 6
```

## Integration Points

### 1. Policy Decision Logging

**Location**: `src/router/policy.rs` in `choose_route()`

```rust
impl RoutingPolicy for ConfigDrivenPolicy {
    fn choose_route(&self, ctx: &RequestContext) -> Result<RouteDecision> {
        // ... existing scoring logic ...

        // Log ML event
        if let Some(ml_logger) = &self.ml_logger {
            let event = MLEvent::RoutingDecision(RoutingDecisionEvent {
                timestamp: Utc::now().to_rfc3339(),
                request_id: ctx.request_id.clone(),
                input_features: InputFeatures::from_context(ctx),
                heuristic_results: HeuristicResults::from_context(ctx),
                decision: PolicyDecisionData {
                    selected_provider: best_provider.clone(),
                    selected_model: best_model.clone(),
                    estimated_cost: cost,
                    matched_capabilities: matched_capabilities.clone(),
                    rationale: rationale.clone(),
                },
                candidate_scores: scored.iter().map(|(p, m, s)| {
                    CandidateScore {
                        provider: p.clone(),
                        model: m.clone(),
                        total_score: *s,
                        // ... decomposed scores
                    }
                }).collect(),
            });

            tokio::spawn(async move {
                ml_logger.log_event(event).await;
            });
        }

        Ok(RouteDecision { /* ... */ })
    }
}
```

### 2. Success/Failure Logging

**Location**: `src/server/mod.rs` in message handlers

```rust
// Success case
match provider.send_message(request).await {
    Ok(response) => {
        let latency_ms = request_start.elapsed().as_millis() as u64;

        // Log ML event
        if let Some(ml_logger) = &state.ml_logger {
            let event = MLEvent::RequestSuccess(RequestSuccessEvent {
                timestamp: Utc::now().to_rfc3339(),
                request_id: ctx.request_id.clone(),
                provider: mapping.provider.clone(),
                model: mapping.actual_model.clone(),
                input_tokens: response.usage.input_tokens,
                output_tokens: response.usage.output_tokens,
                total_tokens: response.usage.input_tokens + response.usage.output_tokens,
                actual_cost: calculate_actual_cost(&response.usage, &provider_config),
                latency_ms,
                ttft_ms: None,  // TODO: Track for streaming
            });

            tokio::spawn(async move {
                ml_logger.log_event(event).await;
            });
        }

        Ok(response)
    }
    Err(e) => {
        // Log failure
        if let Some(ml_logger) = &state.ml_logger {
            let event = MLEvent::RequestFailure(RequestFailureEvent {
                timestamp: Utc::now().to_rfc3339(),
                request_id: ctx.request_id.clone(),
                provider: mapping.provider.clone(),
                model: mapping.actual_model.clone(),
                error_type: classify_error(&e),
                error_message: e.to_string(),
                retry_count: attempts,
                fallback_used: false,
            });

            tokio::spawn(async move {
                ml_logger.log_event(event).await;
            });
        }

        Err(e)
    }
}
```

### 3. Manual Override Logging (Admin UI)

**Location**: New admin endpoint `/api/override`

```rust
async fn record_classification_override(
    State(state): State<Arc<AppState>>,
    Json(override_data): Json<OverrideData>,
) -> Result<Json<()>, AppError> {
    if let Some(ml_logger) = &state.ml_logger {
        let event = MLEvent::ManualOverride(ManualOverrideEvent {
            timestamp: Utc::now().to_rfc3339(),
            request_id: override_data.request_id,
            original_classification: override_data.original,
            corrected_classification: override_data.corrected,
            user_notes: override_data.notes,
        });

        ml_logger.log_event(event).await;
    }

    Ok(Json(()))
}
```

## Data Pipeline

### Training Data Extraction

```bash
#!/bin/bash
# scripts/export_training_data.sh

# Export routing decisions for classifier training
jq -c 'select(.event_type == "RoutingDecision")' \
    ~/.ccm/ml-logs/routing.jsonl > training_routing.jsonl

# Export successes for success rate calculation
jq -c 'select(.event_type == "RequestSuccess")' \
    ~/.ccm/ml-logs/success.jsonl > training_success.jsonl

# Export failures for error analysis
jq -c 'select(.event_type == "RequestFailure")' \
    ~/.ccm/ml-logs/errors.jsonl > training_failures.jsonl

# Export manual overrides for ground truth
jq -c 'select(.event_type == "ManualOverride")' \
    ~/.ccm/ml-logs/overrides.jsonl > training_overrides.jsonl
```

### Training Data Format

**For Classifier Training** (`training_routing.jsonl`):
```json
{
  "request_id": "abc123",
  "features": {
    "total_chars": 1234,
    "estimated_tokens": 456,
    "has_tools": true,
    "keyword_features": { "code_keywords": 5, ... }
  },
  "labels": {
    "complexity": "Moderate",
    "risk": "Low",
    "capabilities": ["code", "writing"]
  }
}
```

**For Success Rate Tracking** (aggregated):
```json
{
  "provider": "anthropic",
  "model": "claude-3.5-sonnet",
  "period": "2024-01-01T00:00:00Z",
  "total_requests": 1000,
  "successful_requests": 950,
  "failed_requests": 50,
  "success_rate": 0.95,
  "avg_cost": 0.042,
  "avg_latency_ms": 1234
}
```

## Performance Considerations

### Async Logging
- All file I/O is async to avoid blocking request handlers
- Events are spawned as separate tasks (`tokio::spawn`)
- Target: <1ms overhead for event serialization

### Sampling Strategy
```rust
impl MLLogger {
    pub async fn log_event(&self, event: MLEvent) {
        if !self.enabled {
            return;
        }

        // Sample based on config
        if rand::random::<f64>() > self.sampling_rate {
            return;  // Skip this event
        }

        // ... write to file
    }
}
```

### Disk Usage Estimates
- Routing decision: ~2KB per event
- Success event: ~500 bytes
- Failure event: ~1KB
- At 1000 req/day: ~2MB/day routing + 500KB/day success = ~2.5MB/day
- At 100,000 req/day: ~200MB/day (manageable with rotation)

## Privacy & Security

### PII Handling
- ❌ **Never log**: Full request bodies, API responses, user messages
- ✅ **Safe to log**: Token counts, model names, timing metrics, error types
- ✅ **Truncated**: First 500 chars of text for feature extraction (no PII expected)

### Access Control
- Log files: `chmod 600` (owner read/write only)
- Directory: `chmod 700`
- Admin UI override endpoint: Requires authentication

## Monitoring & Observability

### Metrics to Track
1. **Log volume**: Events/minute, bytes/minute
2. **Disk usage**: Total log size, rotation frequency
3. **Sampling rate**: Effective vs configured
4. **Write failures**: Failed log operations
5. **Latency**: Time to write log events

### Alerts
- Disk usage >80% of allocated space
- Log write failures >1% of events
- Rotation failures

## Implementation Phases

### Phase 1: Core Infrastructure (Week 1)
- [ ] Implement `MLLogger` struct with JSONL writing
- [ ] Add `request_id` to `RequestContext`
- [ ] Create `InputFeatures` and event structs
- [ ] Add configuration to CLI

### Phase 2: Integration (Week 2)
- [ ] Integrate at policy decision point
- [ ] Integrate at success/failure points
- [ ] Add sampling logic
- [ ] Unit tests

### Phase 3: Rotation & Maintenance (Week 3)
- [ ] Implement `LogRotator`
- [ ] Add background rotation task
- [ ] Create export scripts
- [ ] Documentation

### Phase 4: Admin UI (Week 4)
- [ ] Add override recording endpoint
- [ ] Create UI for manual classification
- [ ] Add log viewer in admin UI
- [ ] Integration tests

## Success Metrics

- ✅ <5ms overhead per request (p99)
- ✅ 100% of routing decisions logged (when enabled)
- ✅ 100% of success/failure events logged
- ✅ Log files rotate automatically at 100MB
- ✅ Sufficient data for classifier training after 1 week
- ✅ No disk space issues for 30 days of logs

## Future Enhancements

1. **Real-time Streaming**: Kafka/Redis integration for real-time analysis
2. **Distributed Tracing**: OpenTelemetry integration
3. **Log Analytics**: Built-in query interface for log analysis
4. **Anomaly Detection**: Alert on unusual routing patterns
5. **A/B Testing Logs**: Track routing experiments
6. **User Feedback Loop**: Allow end-users to report bad routing decisions
