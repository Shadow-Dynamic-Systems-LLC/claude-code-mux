use serde::{Deserialize, Serialize};

/// ML training event types
#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "event_type")]
pub enum MLEvent {
    RoutingDecision(RoutingDecisionEvent),
    RequestSuccess(RequestSuccessEvent),
    RequestFailure(RequestFailureEvent),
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
    pub has_thinking: bool,
    pub temperature: f32,
    pub top_p: f32,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct HeuristicResults {
    pub detected_complexity: String,
    pub detected_risk: String,
    pub detected_capabilities: Vec<String>,
    pub contains_shell_commands: bool,
    pub touching_sensitive_paths: bool,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct PolicyDecisionData {
    pub chosen_provider: String,
    pub chosen_model: String,
    pub final_score: f64,
    pub estimated_cost: f64,
    pub matched_capabilities: Vec<String>,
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
    pub estimated_cost: f64,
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
    pub latency_ms: u64,
}
