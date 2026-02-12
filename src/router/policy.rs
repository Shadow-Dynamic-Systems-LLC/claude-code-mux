use super::context::{RequestContext, RiskLevel, TaskComplexity};
use super::cost::{ProviderCostConfig, ProviderTrust, UsageTracker};
use crate::logging::{MLEvent, MLLogger, RoutingDecisionEvent, InputFeatures, HeuristicResults, PolicyDecisionData, CandidateScore};
use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::sync::{Arc, RwLock};

/// Routing decision from policy engine
#[derive(Debug, Clone)]
pub struct RouteDecision {
    pub provider: String,
    pub model: String,
    #[allow(dead_code)]
    pub max_tokens: Option<u32>,
    #[allow(dead_code)]
    pub flags: RouteFlags,
    pub rationale: String,
    pub estimated_cost: f64,
    #[allow(dead_code)]
    pub matched_capabilities: Vec<String>,
}

/// Flags controlling route behavior
#[allow(dead_code)]
#[derive(Debug, Clone, Default)]
pub struct RouteFlags {
    pub allow_untrusted_providers: bool,
    pub high_risk_only_trusted: bool,
    pub prefer_low_latency: bool,
}

/// Core trait for routing policy implementations
pub trait RoutingPolicy: Send + Sync {
    fn choose_route(&self, ctx: &RequestContext) -> Result<RouteDecision>;
    fn record_usage(&self, provider: &str, model: &str, tokens: u64);
    #[allow(dead_code)]
    fn name(&self) -> &str;
}

/// Configuration-driven policy implementation
pub struct ConfigDrivenPolicy {
    cost_config: CostPolicyConfig,
    complexity_config: ComplexityPolicyConfig,
    risk_config: RiskPolicyConfig,
    capability_config: CapabilityPolicyConfig,
    usage_tracker: Arc<RwLock<UsageTracker>>,
    provider_configs: Vec<ProviderCostConfig>,
    ml_logger: MLLogger,
}

/// Cost policy configuration
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CostPolicyConfig {
    pub max_cost_per_request: f64,
    pub default_budget: f64,
    #[serde(default = "default_cost_weight")]
    pub cost_weight: f64, // Weight in scoring (0.0 - 1.0)
}

impl Default for CostPolicyConfig {
    fn default() -> Self {
        Self {
            max_cost_per_request: 1.0,
            default_budget: 0.1,
            cost_weight: default_cost_weight(),
        }
    }
}

fn default_cost_weight() -> f64 {
    0.30 // Capability-first framework: Cost optimization within capable models
}

/// Complexity policy configuration
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ComplexityPolicyConfig {
    #[serde(default = "default_complexity_weight")]
    pub complexity_weight: f64,
    #[serde(default)]
    pub simple_models: Vec<String>,
    #[serde(default)]
    pub moderate_models: Vec<String>,
    #[serde(default)]
    pub complex_models: Vec<String>,
}

impl Default for ComplexityPolicyConfig {
    fn default() -> Self {
        Self {
            complexity_weight: default_complexity_weight(),
            simple_models: vec![],
            moderate_models: vec![],
            complex_models: vec![],
        }
    }
}

fn default_complexity_weight() -> f64 {
    0.15 // Capability-first framework: Bridges capability gate and cost optimization
}

/// Risk policy configuration
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RiskPolicyConfig {
    #[serde(default = "default_risk_weight")]
    pub risk_weight: f64,
    #[serde(default)]
    pub high_risk_allowed: Vec<String>,
    #[serde(default)]
    pub medium_risk_allowed: Vec<String>,
}

impl Default for RiskPolicyConfig {
    fn default() -> Self {
        Self {
            risk_weight: default_risk_weight(),
            high_risk_allowed: vec![],
            medium_risk_allowed: vec![],
        }
    }
}

fn default_risk_weight() -> f64 {
    0.10 // Capability-first framework: Context-dependent safety multiplier
}

/// Capability policy configuration
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CapabilityPolicyConfig {
    #[serde(default = "default_capability_weight")]
    pub capability_weight: f64,
    #[serde(default)]
    pub required_capabilities: Vec<String>,
    #[serde(default)]
    pub preferred_capabilities: Vec<String>,
    #[serde(default = "default_allow_fallback")]
    pub allow_capability_fallback: bool,
}

impl Default for CapabilityPolicyConfig {
    fn default() -> Self {
        Self {
            capability_weight: default_capability_weight(),
            required_capabilities: vec![],
            preferred_capabilities: vec![],
            allow_capability_fallback: default_allow_fallback(),
        }
    }
}

fn default_capability_weight() -> f64 {
    0.45 // Capability-first framework: Hard gate + primary scoring dimension
}

fn default_allow_fallback() -> bool {
    true
}

impl ConfigDrivenPolicy {
    pub fn new(
        cost_config: CostPolicyConfig,
        complexity_config: ComplexityPolicyConfig,
        risk_config: RiskPolicyConfig,
        capability_config: CapabilityPolicyConfig,
        provider_configs: Vec<ProviderCostConfig>,
        ml_logger: MLLogger,
    ) -> Self {
        // Initialize usage tracker with provider configs
        let mut tracker = UsageTracker::new();
        for config in &provider_configs {
            tracker.register_provider(config.clone());
        }

        Self {
            cost_config,
            complexity_config,
            risk_config,
            capability_config,
            usage_tracker: Arc::new(RwLock::new(tracker)),
            provider_configs,
            ml_logger,
        }
    }

    /// Get all candidate provider/model pairs
    fn get_candidates(&self, ctx: &RequestContext) -> Vec<(String, String)> {
        self.provider_configs
            .iter()
            .filter(|config| {
                // Filter by thinking requirement
                if ctx.has_thinking {
                    if let Some(requires_thinking) = config.requires_thinking {
                        return requires_thinking;
                    }
                }
                true
            })
            .map(|config| (config.provider.clone(), config.model.clone()))
            .collect()
    }

    /// Score a candidate provider/model combination
    fn score_candidate(&self, ctx: &RequestContext, provider: &str, model: &str) -> f64 {
        let tracker = self.usage_tracker.read().expect("RwLock poisoned");

        // Cost score (cheaper is better, 0.0 - 1.0)
        let cost = tracker.effective_cost(
            provider,
            model,
            ctx.token_estimate,
            ctx.requested_output_tokens,
        );
        let max_cost = ctx.budget_override.unwrap_or(self.cost_config.max_cost_per_request);
        let cost_score = if cost > max_cost {
            0.0 // Over budget
        } else {
            1.0 - (cost / max_cost).min(1.0)
        };

        // Complexity score (match between task and model capability)
        let complexity_score = self.complexity_match_score(ctx, model);

        // Risk score (allowed for risk level)
        let risk_score = self.risk_compatibility_score(ctx, provider);

        // Capability score (match between required capabilities and provider capabilities)
        let capability_score = self.capability_match_score(ctx, provider, model);

        // If risk or capability blocks this provider, return 0
        if risk_score == 0.0 || capability_score == 0.0 {
            return 0.0;
        }

        // 4-dimensional weighted total
        self.cost_config.cost_weight * cost_score
            + self.complexity_config.complexity_weight * complexity_score
            + self.risk_config.risk_weight * risk_score
            + self.capability_config.capability_weight * capability_score
    }

    /// Calculate how well a model matches the task complexity
    fn complexity_match_score(&self, ctx: &RequestContext, model: &str) -> f64 {
        match ctx.task_complexity {
            TaskComplexity::Simple => {
                if self
                    .complexity_config
                    .simple_models
                    .iter()
                    .any(|m| model.contains(m))
                {
                    1.0
                } else if self
                    .complexity_config
                    .moderate_models
                    .iter()
                    .any(|m| model.contains(m))
                {
                    0.7 // Can use, but wasteful
                } else {
                    0.5 // Overpowered
                }
            }
            TaskComplexity::Moderate => {
                if self
                    .complexity_config
                    .moderate_models
                    .iter()
                    .any(|m| model.contains(m))
                {
                    1.0
                } else if self
                    .complexity_config
                    .complex_models
                    .iter()
                    .any(|m| model.contains(m))
                {
                    0.8 // Good match
                } else {
                    0.6 // Acceptable
                }
            }
            TaskComplexity::Complex => {
                if self
                    .complexity_config
                    .complex_models
                    .iter()
                    .any(|m| model.contains(m))
                {
                    1.0
                } else if self
                    .complexity_config
                    .moderate_models
                    .iter()
                    .any(|m| model.contains(m))
                {
                    0.5 // Might not be capable
                } else {
                    0.2 // Underpowered
                }
            }
        }
    }

    /// Calculate risk compatibility score
    fn risk_compatibility_score(&self, ctx: &RequestContext, provider: &str) -> f64 {
        // Get provider trust level from config
        let trust_level = self
            .provider_configs
            .iter()
            .find(|c| c.provider == provider)
            .map(|c| c.trust_level)
            .unwrap_or(ProviderTrust::NonSensitiveOnly);

        match ctx.risk_level {
            RiskLevel::Low => 1.0, // All providers OK
            RiskLevel::Medium => {
                // Check if provider is in allowed list OR has sufficient trust
                if self
                    .risk_config
                    .medium_risk_allowed
                    .iter()
                    .any(|p| provider.contains(p))
                    || trust_level >= ProviderTrust::Restricted
                {
                    1.0
                } else {
                    0.0 // Blocked
                }
            }
            RiskLevel::High => {
                // Check if provider is in high-risk allowed list OR has full trust
                if self
                    .risk_config
                    .high_risk_allowed
                    .iter()
                    .any(|p| provider.contains(p))
                    || trust_level >= ProviderTrust::Full
                {
                    1.0
                } else {
                    0.0 // Blocked
                }
            }
        }
    }

    /// Score capability match for a provider
    fn capability_match_score(&self, ctx: &RequestContext, provider: &str, model: &str) -> f64 {
        // Find provider config
        let provider_config = self
            .provider_configs
            .iter()
            .find(|p| p.provider == provider && p.model == model);

        let provider_caps = match provider_config {
            Some(cfg) => &cfg.capabilities,
            None => return 0.5, // Unknown provider, neutral score
        };

        if ctx.capabilities.is_empty() {
            return 1.0; // No specific capability required
        }

        let required_caps: Vec<_> = ctx
            .capabilities
            .iter()
            .filter(|cap| {
                self.capability_config
                    .required_capabilities
                    .contains(&cap.as_str().to_string())
            })
            .collect();

        let preferred_caps: Vec<_> = ctx
            .capabilities
            .iter()
            .filter(|cap| {
                self.capability_config
                    .preferred_capabilities
                    .contains(&cap.as_str().to_string())
            })
            .collect();

        // Check hard requirements
        for cap in &required_caps {
            if !provider_caps.contains(&cap.as_str().to_string()) {
                if self.capability_config.allow_capability_fallback {
                    return 0.1; // Very low score but not zero
                } else {
                    return 0.0; // Hard block
                }
            }
        }

        // Score based on capability matches
        let total_caps = ctx.capabilities.len();
        let matched_caps = ctx
            .capabilities
            .iter()
            .filter(|cap| provider_caps.contains(&cap.as_str().to_string()))
            .count();

        let base_score = if total_caps > 0 {
            matched_caps as f64 / total_caps as f64
        } else {
            1.0
        };

        // Bonus for matching preferred capabilities
        let preferred_bonus = if !preferred_caps.is_empty() {
            let matched_preferred = preferred_caps
                .iter()
                .filter(|cap| provider_caps.contains(&cap.as_str().to_string()))
                .count();
            (matched_preferred as f64 / preferred_caps.len() as f64) * 0.2
        } else {
            0.0
        };

        (base_score + preferred_bonus).min(1.0)
    }
}

impl RoutingPolicy for ConfigDrivenPolicy {
    fn choose_route(&self, ctx: &RequestContext) -> Result<RouteDecision> {
        // Get all candidate models
        let candidates = self.get_candidates(ctx);

        if candidates.is_empty() {
            anyhow::bail!("No candidate providers available for this request");
        }

        // Score each candidate
        let mut scored: Vec<_> = candidates
            .into_iter()
            .map(|(provider, model)| {
                let score = self.score_candidate(ctx, &provider, &model);
                (provider, model, score)
            })
            .collect();

        // Sort by score descending
        scored.sort_by(|a, b| b.2.partial_cmp(&a.2).unwrap_or(std::cmp::Ordering::Equal));

        // Filter to only candidates with non-zero scores
        scored.retain(|(_, _, score)| *score > 0.0);

        if scored.is_empty() {
            anyhow::bail!(
                "No valid candidates for {:?} task with {:?} risk and capabilities {:?}",
                ctx.task_complexity,
                ctx.risk_level,
                ctx.capabilities
            );
        }

        // Try candidates in order until we find one with available capacity
        let tracker = self.usage_tracker.read().expect("RwLock poisoned");
        for (provider, model, score) in &scored {
            let total_tokens = ctx.token_estimate + ctx.requested_output_tokens;
            if tracker.is_available(provider, model, total_tokens) {
                let estimated_cost = tracker.effective_cost(
                    provider,
                    model,
                    ctx.token_estimate,
                    ctx.requested_output_tokens,
                );

                // Collect matched capabilities
                let provider_config = self
                    .provider_configs
                    .iter()
                    .find(|p| p.provider == *provider && p.model == *model);

                let matched_capabilities: Vec<String> = if let Some(cfg) = provider_config {
                    ctx.capabilities
                        .iter()
                        .filter(|cap| cfg.capabilities.contains(&cap.as_str().to_string()))
                        .map(|cap| cap.as_str().to_string())
                        .collect()
                } else {
                    vec![]
                };

                // Log routing decision for ML training
                let ml_event = MLEvent::RoutingDecision(RoutingDecisionEvent {
                    timestamp: MLLogger::timestamp(),
                    request_id: ctx.request_id.clone(),
                    input_features: InputFeatures {
                        model_requested: ctx.request.model.clone(),
                        message_count: ctx.request.messages.len(),
                        total_chars: ctx.request.messages.iter()
                            .map(|m| match &m.content {
                                crate::models::MessageContent::Text(t) => t.len(),
                                crate::models::MessageContent::Blocks(blocks) => {
                                    blocks.iter().map(|block| match block {
                                        crate::models::ContentBlock::Text { text } => text.len(),
                                        crate::models::ContentBlock::Image { .. } => 100, // Estimate
                                        crate::models::ContentBlock::ToolUse { .. } => 50, // Estimate
                                        crate::models::ContentBlock::ToolResult { .. } => 50, // Estimate
                                        crate::models::ContentBlock::Thinking { .. } => 200, // Estimate
                                    }).sum()
                                }
                            })
                            .sum(),
                        estimated_tokens: ctx.token_estimate as usize,
                        requested_output_tokens: ctx.requested_output_tokens as usize,
                        has_system_prompt: ctx.request.system.is_some(),
                        has_tools: ctx.has_tools,
                        tool_count: ctx.tool_count,
                        has_thinking: ctx.has_thinking,
                        temperature: ctx.temperature,
                        top_p: ctx.top_p,
                    },
                    heuristic_results: HeuristicResults {
                        detected_complexity: format!("{:?}", ctx.task_complexity),
                        detected_risk: format!("{:?}", ctx.risk_level),
                        detected_capabilities: ctx.capabilities.iter()
                            .map(|c| c.as_str().to_string())
                            .collect(),
                        contains_shell_commands: ctx.contains_shell_commands,
                        touching_sensitive_paths: ctx.touching_sensitive_paths,
                    },
                    decision: PolicyDecisionData {
                        chosen_provider: provider.clone(),
                        chosen_model: model.clone(),
                        final_score: *score,
                        estimated_cost,
                        matched_capabilities: matched_capabilities.clone(),
                    },
                    candidate_scores: {
                        let budget = ctx.budget_override.unwrap_or(self.cost_config.max_cost_per_request);
                        scored.iter()
                            .map(|(p, m, s)| {
                                let cost = tracker.effective_cost(p, m, ctx.token_estimate, ctx.requested_output_tokens);
                                CandidateScore {
                                    provider: p.clone(),
                                    model: m.clone(),
                                    total_score: *s,
                                    cost_score: if cost > budget { 0.0 } else { 1.0 - (cost / budget).min(1.0) },
                                    complexity_score: self.complexity_match_score(ctx, m),
                                    risk_score: self.risk_compatibility_score(ctx, p),
                                    capability_score: self.capability_match_score(ctx, p, m),
                                    estimated_cost: cost,
                                }
                            })
                            .collect()
                    },
                });

                // Log asynchronously to avoid blocking (only if enabled)
                if self.ml_logger.is_enabled() {
                    let logger = self.ml_logger.clone();
                    tokio::spawn(async move {
                        logger.log_event(ml_event).await;
                    });
                }

                return Ok(RouteDecision {
                    provider: provider.clone(),
                    model: model.clone(),
                    max_tokens: Some(ctx.requested_output_tokens as u32),
                    flags: RouteFlags {
                        allow_untrusted_providers: ctx.risk_level == RiskLevel::Low,
                        high_risk_only_trusted: ctx.risk_level == RiskLevel::High,
                        prefer_low_latency: ctx.task_complexity == TaskComplexity::Simple,
                    },
                    rationale: format!(
                        "Selected {}/{} (score: {:.2}, cost: ${:.4}, capabilities: {:?}) for {:?} task with {:?} risk",
                        provider, model, score, estimated_cost, matched_capabilities, ctx.task_complexity, ctx.risk_level
                    ),
                    estimated_cost,
                    matched_capabilities,
                });
            }
        }

        // All candidates exhausted
        anyhow::bail!("All candidate providers have exhausted their quotas");
    }

    fn record_usage(&self, provider: &str, model: &str, tokens: u64) {
        let mut tracker = self.usage_tracker.write().expect("RwLock poisoned");
        tracker.record_usage(provider, model, tokens);
    }

    fn name(&self) -> &str {
        "ConfigDrivenPolicy"
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{AnthropicRequest, Message, MessageContent};
    use crate::router::cost::{LatencyClass, PricingModel, ResetPeriod};

    fn make_test_config() -> ProviderCostConfig {
        ProviderCostConfig {
            provider: "test_provider".to_string(),
            model: "test_model".to_string(),
            cost_per_1m_input: 0.05,
            cost_per_1m_output: 0.10,
            pricing_model: PricingModel::PayAsYouGo,
            reset_period: ResetPeriod::Daily,
            max_context_tokens: 100000,
            hard_cap_tokens: None,
            rpm_limit: None,
            tpm_limit: None,
            latency_class: LatencyClass::Fast,
            trust_level: ProviderTrust::Full,
            requires_thinking: None,
            capabilities: vec!["code".to_string(), "writing".to_string()],
        }
    }

    fn make_simple_request() -> AnthropicRequest {
        AnthropicRequest {
            model: "test_model".to_string(),
            messages: vec![Message {
                role: "user".to_string(),
                content: MessageContent::Text("Hello!".to_string()),
            }],
            max_tokens: 1024,
            thinking: None,
            temperature: None,
            top_p: None,
            top_k: None,
            stop_sequences: None,
            stream: None,
            metadata: None,
            system: None,
            tools: None,
        }
    }

    #[test]
    fn test_policy_basic_routing() {
        let policy = ConfigDrivenPolicy::new(
            CostPolicyConfig {
                max_cost_per_request: 1.0,
                default_budget: 0.1,
                cost_weight: 0.25,
            },
            ComplexityPolicyConfig {
                complexity_weight: 0.25,
                simple_models: vec!["test_model".to_string()],
                moderate_models: vec![],
                complex_models: vec![],
            },
            RiskPolicyConfig {
                risk_weight: 0.25,
                high_risk_allowed: vec!["test_provider".to_string()],
                medium_risk_allowed: vec!["test_provider".to_string()],
            },
            CapabilityPolicyConfig::default(),
            vec![make_test_config()],
            MLLogger::new(std::env::temp_dir().join("ccm-ml-test"), false, 0.0),
        );

        let req = make_simple_request();
        let ctx = RequestContext::from_request(req);

        let decision = policy.choose_route(&ctx).expect("Should route successfully");

        assert_eq!(decision.provider, "test_provider");
        assert_eq!(decision.model, "test_model");
        assert!(decision.estimated_cost >= 0.0);
        assert!(!decision.matched_capabilities.is_empty());
    }

    #[test]
    fn test_policy_risk_blocking() {
        let mut config = make_test_config();
        config.trust_level = ProviderTrust::NonSensitiveOnly;

        let policy = ConfigDrivenPolicy::new(
            CostPolicyConfig {
                max_cost_per_request: 1.0,
                default_budget: 0.1,
                cost_weight: 0.25,
            },
            ComplexityPolicyConfig {
                complexity_weight: 0.25,
                simple_models: vec![],
                moderate_models: vec![],
                complex_models: vec![],
            },
            RiskPolicyConfig {
                risk_weight: 0.25,
                high_risk_allowed: vec![], // Empty - should block high risk
                medium_risk_allowed: vec![],
            },
            CapabilityPolicyConfig::default(),
            vec![config],
            MLLogger::new(std::env::temp_dir().join("ccm-ml-test"), false, 0.0),
        );

        let mut req = make_simple_request();
        // Add shell command tool to make it high risk
        req.tools = Some(vec![crate::models::Tool {
            r#type: Some("function".to_string()),
            name: Some("bash_execute".to_string()),
            description: None,
            input_schema: None,
        }]);

        let ctx = RequestContext::from_request(req);
        assert_eq!(ctx.risk_level, RiskLevel::High);

        let result = policy.choose_route(&ctx);
        assert!(result.is_err()); // Should be blocked
    }
}
