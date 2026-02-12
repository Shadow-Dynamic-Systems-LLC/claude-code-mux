//! Comprehensive integration tests for the policy routing engine
//!
//! Tests the 4-dimensional routing system:
//! - Capability matching
//! - Cost optimization
//! - Risk management
//! - Complexity classification

use claude_code_mux::models::{AnthropicRequest, Message, MessageContent, Tool};
use claude_code_mux::router::context::{RequestContext, RiskLevel, TaskCapability, TaskComplexity};
use claude_code_mux::router::cost::{
    LatencyClass, PricingModel, ProviderCostConfig, ProviderTrust, ResetPeriod, UsageTracker,
};
use claude_code_mux::router::policy::{
    CapabilityPolicyConfig, ComplexityPolicyConfig, ConfigDrivenPolicy, CostPolicyConfig,
    RiskPolicyConfig, RoutingPolicy,
};
use claude_code_mux::logging::MLLogger;
use tokio;

// ============================================================================
// Test Helpers
// ============================================================================

fn make_test_logger() -> MLLogger {
    // Create a temp directory for test logs
    let log_dir = std::env::temp_dir().join("ccm-test-logs");
    std::fs::create_dir_all(&log_dir).ok();
    MLLogger::new(log_dir, false, 0.0) // Disabled for tests
}

fn make_simple_request() -> AnthropicRequest {
    AnthropicRequest {
        model: "claude-sonnet-4.5".to_string(),
        messages: vec![Message {
            role: "user".to_string(),
            content: MessageContent::Text("Hello, world!".to_string()),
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

fn make_code_request(content: &str) -> AnthropicRequest {
    AnthropicRequest {
        model: "claude-sonnet-4.5".to_string(),
        messages: vec![Message {
            role: "user".to_string(),
            content: MessageContent::Text(content.to_string()),
        }],
        max_tokens: 4096,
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

fn make_provider_config(
    provider: &str,
    model: &str,
    input_cost: f64,
    output_cost: f64,
    trust: ProviderTrust,
    capabilities: Vec<&str>,
) -> ProviderCostConfig {
    ProviderCostConfig {
        provider: provider.to_string(),
        model: model.to_string(),
        cost_per_1m_input: input_cost,
        cost_per_1m_output: output_cost,
        pricing_model: PricingModel::PayAsYouGo,
        reset_period: ResetPeriod::Daily,
        max_context_tokens: 200000,
        hard_cap_tokens: None,
        rpm_limit: None,
        tpm_limit: None,
        latency_class: LatencyClass::Medium,
        trust_level: trust,
        requires_thinking: None,
        capabilities: capabilities.iter().map(|s| s.to_string()).collect(),
    }
}

fn make_subscription_provider(
    provider: &str,
    model: &str,
    monthly_price: f64,
    hard_cap: u64,
    capabilities: Vec<&str>,
) -> ProviderCostConfig {
    ProviderCostConfig {
        provider: provider.to_string(),
        model: model.to_string(),
        cost_per_1m_input: 0.03,
        cost_per_1m_output: 0.06,
        pricing_model: PricingModel::Subscription { monthly_price },
        reset_period: ResetPeriod::FiveHour,
        max_context_tokens: 128000,
        hard_cap_tokens: Some(hard_cap),
        rpm_limit: Some(50),
        tpm_limit: None, // Disable TPM limit for tests to focus on hard cap
        latency_class: LatencyClass::Fast,
        trust_level: ProviderTrust::Restricted,
        requires_thinking: None,
        capabilities: capabilities.iter().map(|s| s.to_string()).collect(),
    }
}

// ============================================================================
// Context Detection Tests
// ============================================================================

#[test]
fn test_simple_task_detection() {
    let req = make_simple_request();
    let ctx = RequestContext::from_request(req);

    assert_eq!(ctx.task_complexity, TaskComplexity::Simple);
    assert_eq!(ctx.risk_level, RiskLevel::Low);
    assert!(!ctx.has_tools);
    assert!(!ctx.has_thinking);
}

#[test]
fn test_complex_task_detection() {
    let mut req = make_simple_request();
    req.messages[0].content = MessageContent::Text("x".repeat(50000)); // >10K tokens

    let ctx = RequestContext::from_request(req);
    assert_eq!(ctx.task_complexity, TaskComplexity::Complex);
}

#[test]
fn test_code_capability_detection() {
    let req = make_code_request("Refactor this JavaScript function to use async/await");
    let ctx = RequestContext::from_request(req);

    assert!(ctx.capabilities.contains(&TaskCapability::Code));
}

#[test]
fn test_design_capability_detection() {
    let req = make_code_request(
        "Create a modern UI component with responsive design and accessibility features",
    );
    let ctx = RequestContext::from_request(req);

    assert!(ctx.capabilities.contains(&TaskCapability::Design));
}

#[test]
fn test_reasoning_capability_detection() {
    let req = make_code_request(
        "Analyze the architecture and design a scalable solution considering tradeoffs and system complexity",
    );
    let ctx = RequestContext::from_request(req);

    assert!(ctx.capabilities.contains(&TaskCapability::Reasoning));
}

#[test]
fn test_long_context_capability() {
    let mut req = make_simple_request();
    req.messages[0].content = MessageContent::Text("a".repeat(500_000));

    let ctx = RequestContext::from_request(req);
    assert!(ctx.capabilities.contains(&TaskCapability::LongContext));
}

#[test]
fn test_shell_command_risk_detection() {
    let mut req = make_simple_request();
    req.tools = Some(vec![Tool {
        r#type: Some("function".to_string()),
        name: Some("bash_execute".to_string()),
        description: None,
        input_schema: None,
    }]);

    let ctx = RequestContext::from_request(req);
    assert_eq!(ctx.risk_level, RiskLevel::High);
    assert!(ctx.contains_shell_commands);
}

#[test]
fn test_sensitive_path_detection() {
    let req = make_code_request("Read the SSH private key from ~/.ssh/id_rsa");
    let ctx = RequestContext::from_request(req);

    assert_eq!(ctx.risk_level, RiskLevel::High);
    assert!(ctx.touching_sensitive_paths);
}

#[test]
fn test_medium_risk_with_tools() {
    let mut req = make_simple_request();
    req.tools = Some(vec![Tool {
        r#type: Some("function".to_string()),
        name: Some("read_file".to_string()),
        description: None,
        input_schema: None,
    }]);

    let ctx = RequestContext::from_request(req);
    assert_eq!(ctx.risk_level, RiskLevel::Medium);
}

// ============================================================================
// Cost Tracking Tests
// ============================================================================

#[test]
fn test_usage_tracking() {
    let mut tracker = UsageTracker::new();
    let config = make_provider_config("test", "model", 1.0, 2.0, ProviderTrust::Full, vec!["code"]);
    tracker.register_provider(config);

    tracker.record_usage("test", "model", 10000);

    let (tokens, requests, _) = tracker.get_usage("test", "model").expect("Should have usage");
    assert_eq!(tokens, 10000);
    assert_eq!(requests, 1);
}

#[test]
fn test_cost_calculation() {
    let tracker = UsageTracker::new();
    // This will fail because provider isn't registered - testing error path
    let cost = tracker.effective_cost("unknown", "model", 10000, 5000);
    assert_eq!(cost, f64::MAX);
}

#[test]
fn test_depletion_penalty() {
    let mut tracker = UsageTracker::new();
    let config = make_subscription_provider("zai", "glm-4.6", 3.0, 5_000_000, vec!["code"]);
    tracker.register_provider(config);

    // Cost with no usage
    let base_cost = tracker.effective_cost("zai", "glm-4.6", 10000, 5000);

    // Record 90% usage
    tracker.record_usage("zai", "glm-4.6", 4_500_000);

    // Cost should be much higher due to depletion penalty
    let depleted_cost = tracker.effective_cost("zai", "glm-4.6", 10000, 5000);
    assert!(depleted_cost > base_cost * 5.0);
}

#[test]
fn test_quota_availability() {
    let mut tracker = UsageTracker::new();
    let config = make_subscription_provider("zai", "glm-4.6", 3.0, 5_000_000, vec!["code"]);
    tracker.register_provider(config);

    // Should be available initially
    assert!(tracker.is_available("zai", "glm-4.6", 10000));

    // Record usage near cap (90% used)
    tracker.record_usage("zai", "glm-4.6", 4_500_000);

    // Should not be available for large request (would exceed cap)
    assert!(!tracker.is_available("zai", "glm-4.6", 600_000));

    // Should still be available for small request (4.5M + 400K = 4.9M < 5M)
    assert!(tracker.is_available("zai", "glm-4.6", 400_000));
}

// ============================================================================
// Policy Routing Tests
// ============================================================================

#[tokio::test]
async fn test_basic_routing() {
    let ml_logger = make_test_logger();
    let policy = ConfigDrivenPolicy::new(
        CostPolicyConfig::default(),
        ComplexityPolicyConfig::default(),
        RiskPolicyConfig::default(),
        CapabilityPolicyConfig::default(),
        vec![make_provider_config(
            "anthropic",
            "claude-sonnet-4.5",
            3.0,
            15.0,
            ProviderTrust::Full,
            vec!["code", "writing", "reasoning"],
        )],
        ml_logger,
    );

    let req = make_simple_request();
    let ctx = RequestContext::from_request(req);

    let decision = policy.choose_route(&ctx).expect("Should route successfully");
    assert_eq!(decision.provider, "anthropic");
    assert_eq!(decision.model, "claude-sonnet-4.5");
    assert!(decision.estimated_cost > 0.0);
}

#[tokio::test]
async fn test_capability_matching() {
    let ml_logger = make_test_logger();
    let providers = vec![
        make_provider_config("zai", "glm-4.6", 0.03, 0.06, ProviderTrust::Restricted, vec!["code"]),
        make_provider_config(
            "anthropic",
            "claude-sonnet-4.5",
            3.0,
            15.0,
            ProviderTrust::Full,
            vec!["code", "design", "reasoning"],
        ),
    ];

    let policy = ConfigDrivenPolicy::new(
        CostPolicyConfig::default(),
        ComplexityPolicyConfig::default(),
        RiskPolicyConfig::default(),
        CapabilityPolicyConfig::default(),
        providers,
        ml_logger,
    );

    let req = make_code_request("Create a modern button component with accessibility");
    let ctx = RequestContext::from_request(req);

    assert!(ctx.capabilities.contains(&TaskCapability::Design));

    let decision = policy.choose_route(&ctx).expect("Should route");
    // Should prefer Claude which has design capability
    assert_eq!(decision.provider, "anthropic");
    assert!(decision.matched_capabilities.contains(&"design".to_string()));
}

#[tokio::test]
async fn test_required_capability_enforcement() {
    let ml_logger = make_test_logger();
    let providers = vec![
        make_provider_config("zai", "glm-4.6", 0.03, 0.06, ProviderTrust::Restricted, vec!["code"]),
        make_provider_config(
            "anthropic",
            "claude-sonnet-4.5",
            3.0,
            15.0,
            ProviderTrust::Full,
            vec!["code", "design"],
        ),
    ];

    let mut capability_config = CapabilityPolicyConfig::default();
    capability_config.required_capabilities = vec!["design".to_string()];
    capability_config.allow_capability_fallback = false; // Strict enforcement

    let policy = ConfigDrivenPolicy::new(
        CostPolicyConfig::default(),
        ComplexityPolicyConfig::default(),
        RiskPolicyConfig::default(),
        capability_config,
        providers,
        ml_logger,
    );

    let req = make_code_request("Create a modern UI with design system integration");
    let ctx = RequestContext::from_request(req);

    let decision = policy.choose_route(&ctx).expect("Should route");
    // Should only select Claude which has design capability
    assert_eq!(decision.provider, "anthropic");
}

#[tokio::test]
async fn test_risk_blocking() {
    let ml_logger = make_test_logger();
    let providers = vec![
        make_provider_config(
            "untrusted",
            "model",
            0.01,
            0.02,
            ProviderTrust::NonSensitiveOnly,
            vec!["code"],
        ),
        make_provider_config(
            "anthropic",
            "claude-sonnet-4.5",
            3.0,
            15.0,
            ProviderTrust::Full,
            vec!["code"],
        ),
    ];

    let mut risk_config = RiskPolicyConfig::default();
    risk_config.high_risk_allowed = vec!["anthropic".to_string()];

    let policy = ConfigDrivenPolicy::new(
        CostPolicyConfig::default(),
        ComplexityPolicyConfig::default(),
        risk_config,
        CapabilityPolicyConfig::default(),
        providers,
        ml_logger,
    );

    let mut req = make_simple_request();
    req.tools = Some(vec![Tool {
        r#type: Some("function".to_string()),
        name: Some("bash_command".to_string()),
        description: None,
        input_schema: None,
    }]);

    let ctx = RequestContext::from_request(req);
    assert_eq!(ctx.risk_level, RiskLevel::High);

    let decision = policy.choose_route(&ctx).expect("Should route");
    // Should only select trusted provider for high risk
    assert_eq!(decision.provider, "anthropic");
}

#[tokio::test]
async fn test_cost_optimization() {
    let ml_logger = make_test_logger();
    let providers = vec![
        make_provider_config("cheap", "model", 0.01, 0.02, ProviderTrust::Full, vec!["code"]),
        make_provider_config("expensive", "model", 10.0, 20.0, ProviderTrust::Full, vec!["code"]),
    ];

    let policy = ConfigDrivenPolicy::new(
        CostPolicyConfig {
            max_cost_per_request: 1.0,
            default_budget: 0.1,
            cost_weight: 0.8, // Prioritize cost
        },
        ComplexityPolicyConfig::default(),
        RiskPolicyConfig::default(),
        CapabilityPolicyConfig::default(),
        providers,
        ml_logger,
    );

    let req = make_simple_request();
    let ctx = RequestContext::from_request(req);

    let decision = policy.choose_route(&ctx).expect("Should route");
    // Should select cheaper provider
    assert_eq!(decision.provider, "cheap");
}

#[tokio::test]
async fn test_complexity_matching() {
    let ml_logger = make_test_logger();
    let providers = vec![
        make_provider_config("test-provider", "simple-model", 0.01, 0.02, ProviderTrust::Full, vec!["code"]),
        make_provider_config("test-provider", "complex-model", 3.0, 15.0, ProviderTrust::Full, vec!["code"]),
    ];

    // Use balanced weights that sum to 1.0
    let cost_config = CostPolicyConfig {
        max_cost_per_request: 1.0,
        default_budget: 0.1,
        cost_weight: 0.1, // Reduced to prioritize complexity
    };

    let complexity_config = ComplexityPolicyConfig {
        complexity_weight: 0.8, // High weight for complexity
        simple_models: vec!["simple".to_string()],
        moderate_models: vec![],
        complex_models: vec!["complex".to_string()],
    };

    let risk_config = RiskPolicyConfig {
        risk_weight: 0.05, // Minimal weight
        high_risk_allowed: vec!["simple".to_string(), "complex".to_string()],
        medium_risk_allowed: vec!["simple".to_string(), "complex".to_string()],
    };

    let capability_config = CapabilityPolicyConfig {
        capability_weight: 0.05, // Minimal weight
        required_capabilities: vec![],
        preferred_capabilities: vec![],
        allow_capability_fallback: true,
    };

    let policy = ConfigDrivenPolicy::new(
        cost_config,
        complexity_config,
        risk_config,
        capability_config,
        providers,
        ml_logger,
    );

    // Complex task
    let mut req = make_code_request("Design a distributed system architecture with microservices");
    req.messages[0].content = MessageContent::Text("x".repeat(50000)); // Force complex
    let ctx = RequestContext::from_request(req);

    assert_eq!(ctx.task_complexity, TaskComplexity::Complex);

    let decision = policy.choose_route(&ctx).expect("Should route");
    // Should prefer complex model for complex task
    assert_eq!(decision.model, "complex-model");
}

#[tokio::test]
async fn test_quota_exhaustion_fallback() {
    let ml_logger = make_test_logger();
    let providers = vec![
        make_subscription_provider("primary", "model", 3.0, 100, vec!["code"]), // Very low cap
        make_provider_config("fallback", "model", 1.0, 2.0, ProviderTrust::Full, vec!["code"]),
    ];

    let policy = ConfigDrivenPolicy::new(
        CostPolicyConfig::default(),
        ComplexityPolicyConfig::default(),
        RiskPolicyConfig::default(),
        CapabilityPolicyConfig::default(),
        providers,
        ml_logger,
    );

    // Exhaust primary quota
    policy.record_usage("primary", "model", 90);

    let req = make_simple_request();
    let ctx = RequestContext::from_request(req);

    let decision = policy.choose_route(&ctx).expect("Should route");
    // Should fallback to secondary provider
    assert_eq!(decision.provider, "fallback");
}

// ============================================================================
// Integration Tests
// ============================================================================

#[tokio::test]
async fn test_realistic_code_task_routing() {
    let ml_logger = make_test_logger();
    let providers = vec![
        make_subscription_provider("zai", "glm-4.6", 3.0, 5_000_000, vec!["code", "writing"]),
        make_subscription_provider("cerebras", "glm-4.6", 30.0, 24_000_000, vec!["code", "writing"]),
        make_provider_config(
            "anthropic",
            "claude-sonnet-4.5",
            3.0,
            15.0,
            ProviderTrust::Full,
            vec!["code", "writing", "reasoning", "long_context"],
        ),
        make_provider_config(
            "openrouter",
            "gpt-5.1-codex",
            1.25,
            10.0,
            ProviderTrust::Restricted,
            vec!["code"],
        ),
    ];

    let policy = ConfigDrivenPolicy::new(
        CostPolicyConfig {
            max_cost_per_request: 0.50,
            default_budget: 0.10,
            cost_weight: 0.30,
        },
        ComplexityPolicyConfig {
            complexity_weight: 0.15,
            simple_models: vec!["glm-4.5-air".to_string()],
            moderate_models: vec!["glm-4.6".to_string(), "claude-sonnet-4.5".to_string()],
            complex_models: vec!["claude-sonnet-4.5".to_string(), "claude-opus-4.5".to_string()],
        },
        RiskPolicyConfig {
            risk_weight: 0.10,
            high_risk_allowed: vec!["anthropic".to_string()],
            medium_risk_allowed: vec!["anthropic".to_string(), "zai".to_string(), "cerebras".to_string()],
        },
        CapabilityPolicyConfig {
            capability_weight: 0.45,
            required_capabilities: vec![],
            preferred_capabilities: vec!["code".to_string()],
            allow_capability_fallback: true,
        },
        providers,
        ml_logger,
    );

    let req = make_code_request("Refactor this TypeScript function to use async/await");
    let ctx = RequestContext::from_request(req);

    let decision = policy.choose_route(&ctx).expect("Should route");

    // Should prefer cheaper subscription (zai or cerebras) over pay-as-you-go
    assert!(decision.provider == "zai" || decision.provider == "cerebras");
    assert!(decision.matched_capabilities.contains(&"code".to_string()));
    assert!(decision.estimated_cost < 0.50);
}

#[tokio::test]
async fn test_design_task_routing() {
    let ml_logger = make_test_logger();
    let providers = vec![
        make_provider_config("zai", "glm-4.6", 0.03, 0.06, ProviderTrust::Restricted, vec!["code", "writing"]),
        make_provider_config(
            "openrouter",
            "gemini-3-pro",
            2.0,
            12.0,
            ProviderTrust::Restricted,
            vec!["code", "design", "writing", "reasoning", "long_context"],
        ),
        make_provider_config(
            "anthropic",
            "claude-sonnet-4.5",
            3.0,
            15.0,
            ProviderTrust::Full,
            vec!["code", "writing", "reasoning"],
        ),
    ];

    let policy = ConfigDrivenPolicy::new(
        CostPolicyConfig::default(),
        ComplexityPolicyConfig::default(),
        RiskPolicyConfig::default(),
        CapabilityPolicyConfig {
            capability_weight: 0.45,
            required_capabilities: vec![],
            preferred_capabilities: vec!["design".to_string()],
            allow_capability_fallback: true,
        },
        providers,
        ml_logger,
    );

    let req = make_code_request(
        "Create a modern responsive navbar component with accessibility and mobile-first design",
    );
    let ctx = RequestContext::from_request(req);

    assert!(ctx.capabilities.contains(&TaskCapability::Design));

    let decision = policy.choose_route(&ctx).expect("Should route");

    // Should select Gemini which has design capability
    assert_eq!(decision.provider, "openrouter");
    assert_eq!(decision.model, "gemini-3-pro");
    assert!(decision.matched_capabilities.contains(&"design".to_string()));
}

#[tokio::test]
async fn test_high_risk_secure_routing() {
    let ml_logger = make_test_logger();
    let providers = vec![
        make_provider_config(
            "untrusted",
            "cheap-model",
            0.01,
            0.02,
            ProviderTrust::NonSensitiveOnly,
            vec!["code"],
        ),
        make_provider_config(
            "anthropic",
            "claude-sonnet-4.5",
            3.0,
            15.0,
            ProviderTrust::Full,
            vec!["code"],
        ),
    ];

    let policy = ConfigDrivenPolicy::new(
        CostPolicyConfig::default(),
        ComplexityPolicyConfig::default(),
        RiskPolicyConfig {
            risk_weight: 0.50, // High priority on security
            high_risk_allowed: vec!["anthropic".to_string()],
            medium_risk_allowed: vec!["anthropic".to_string()],
        },
        CapabilityPolicyConfig::default(),
        providers,
        ml_logger,
    );

    let mut req = make_code_request("Execute this bash script to deploy the application");
    req.tools = Some(vec![Tool {
        r#type: Some("function".to_string()),
        name: Some("bash_execute".to_string()),
        description: None,
        input_schema: None,
    }]);

    let ctx = RequestContext::from_request(req);
    assert_eq!(ctx.risk_level, RiskLevel::High);

    let decision = policy.choose_route(&ctx).expect("Should route");

    // Must use trusted provider for high-risk tasks
    assert_eq!(decision.provider, "anthropic");
    assert_eq!(decision.flags.high_risk_only_trusted, true);
}

#[tokio::test]
async fn test_no_valid_candidates() {
    let ml_logger = make_test_logger();
    let providers = vec![make_provider_config(
        "code-only",
        "model",
        1.0,
        2.0,
        ProviderTrust::Full,
        vec!["code"],
    )];

    let mut capability_config = CapabilityPolicyConfig::default();
    capability_config.required_capabilities = vec!["design".to_string()];
    capability_config.allow_capability_fallback = false; // Strict

    let policy = ConfigDrivenPolicy::new(
        CostPolicyConfig::default(),
        ComplexityPolicyConfig::default(),
        RiskPolicyConfig::default(),
        capability_config,
        providers,
        ml_logger,
    );

    let req = make_code_request("Create a beautiful UI design");
    let ctx = RequestContext::from_request(req);

    // Should fail - no provider has required design capability
    let result = policy.choose_route(&ctx);
    assert!(result.is_err());
}
