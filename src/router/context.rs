use crate::models::{AnthropicRequest, ContentBlock, MessageContent, SystemPrompt};

/// Extended request context for policy evaluation
#[derive(Debug, Clone)]
pub struct RequestContext {
    /// Unique request identifier for logging and tracing
    pub request_id: String,

    /// Original Anthropic request
    pub request: AnthropicRequest,

    /// Estimated input tokens (heuristic: ~4 chars/token)
    pub token_estimate: usize,

    /// Requested output tokens
    pub requested_output_tokens: usize,

    /// Classified task complexity
    pub task_complexity: TaskComplexity,

    /// Request characteristics
    pub temperature: f32,
    pub top_p: f32,
    pub has_tools: bool,
    pub tool_count: usize,
    #[allow(dead_code)]
    pub file_count: usize,
    pub has_thinking: bool,

    /// Risk assessment
    pub risk_level: RiskLevel,
    pub contains_shell_commands: bool,
    pub touching_sensitive_paths: bool,

    /// Capability detection
    pub capabilities: Vec<TaskCapability>,

    /// Metadata from headers or config
    #[allow(dead_code)]
    pub origin_tag: Option<String>,
    pub budget_override: Option<f64>,
}

/// Task complexity classification
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaskComplexity {
    /// Short prompt, no tools, single file
    Simple,
    /// Medium length, some code, basic tools
    Moderate,
    /// Long context, multi-file, planning
    Complex,
}

/// Risk level for security/trust decisions
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum RiskLevel {
    /// No tools, read-only operations
    Low,
    /// Basic tools, limited write access
    Medium,
    /// Shell commands, sensitive file access
    High,
}

/// Task capability requirements
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum TaskCapability {
    /// Code generation, refactoring, debugging
    Code,
    /// Visual design, image generation, UI/UX work
    Design,
    /// Long-context analysis (>100K tokens)
    LongContext,
    /// Complex reasoning, planning, problem-solving
    Reasoning,
    /// Language translation, localization
    Translation,
    /// Creative writing, documentation, articles
    Writing,
    /// Data analysis, statistics, visualization
    DataAnalysis,
}

impl TaskCapability {
    /// Get all capability types
    #[allow(dead_code)]
    pub fn all() -> Vec<Self> {
        vec![
            Self::Code,
            Self::Design,
            Self::LongContext,
            Self::Reasoning,
            Self::Translation,
            Self::Writing,
            Self::DataAnalysis,
        ]
    }

    /// Get capability name for configuration
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Code => "code",
            Self::Design => "design",
            Self::LongContext => "long_context",
            Self::Reasoning => "reasoning",
            Self::Translation => "translation",
            Self::Writing => "writing",
            Self::DataAnalysis => "data_analysis",
        }
    }

    /// Parse from string
    #[allow(dead_code)]
    pub fn from_str(s: &str) -> Option<Self> {
        match s.to_lowercase().as_str() {
            "code" => Some(Self::Code),
            "design" => Some(Self::Design),
            "long_context" | "longcontext" => Some(Self::LongContext),
            "reasoning" => Some(Self::Reasoning),
            "translation" => Some(Self::Translation),
            "writing" => Some(Self::Writing),
            "data_analysis" | "dataanalysis" => Some(Self::DataAnalysis),
            _ => None,
        }
    }
}

impl RequestContext {
    /// Build request context from Anthropic request
    pub fn from_request(req: AnthropicRequest) -> Self {
        let request_id = uuid::Uuid::new_v4().to_string();
        let token_estimate = Self::estimate_tokens(&req);
        let task_complexity = Self::classify_complexity(&req, token_estimate);
        let risk_level = Self::assess_risk(&req);
        let capabilities = Self::detect_capabilities(&req, token_estimate);

        Self {
            request_id,
            requested_output_tokens: req.max_tokens as usize,
            token_estimate,
            task_complexity,
            temperature: req.temperature.unwrap_or(1.0),
            top_p: req.top_p.unwrap_or(1.0),
            has_tools: req.tools.as_ref().map_or(false, |t| !t.is_empty()),
            tool_count: req.tools.as_ref().map_or(0, |t| t.len()),
            file_count: Self::count_files(&req),
            has_thinking: req
                .thinking
                .as_ref()
                .map_or(false, |t| t.r#type == "enabled"),
            risk_level,
            contains_shell_commands: Self::detect_shell_commands(&req),
            touching_sensitive_paths: Self::detect_sensitive_paths(&req),
            capabilities,
            request: req,
            origin_tag: None,
            budget_override: None,
        }
    }

    /// Estimate token count using simple heuristic (~4 chars per token)
    fn estimate_tokens(req: &AnthropicRequest) -> usize {
        let mut total = 0;

        // System prompt
        if let Some(sys) = &req.system {
            match sys {
                SystemPrompt::Text(text) => {
                    total += text.len() / 4;
                }
                SystemPrompt::Blocks(blocks) => {
                    for block in blocks {
                        total += block.text.len() / 4;
                    }
                }
            }
        }

        // Messages
        for msg in &req.messages {
            match &msg.content {
                MessageContent::Text(text) => {
                    total += text.len() / 4;
                }
                MessageContent::Blocks(blocks) => {
                    for block in blocks {
                        total += Self::estimate_block_tokens(block);
                    }
                }
            }
        }

        // Tools (schema adds tokens)
        if let Some(tools) = &req.tools {
            total += tools.len() * 100; // Rough estimate per tool
        }

        total
    }

    /// Estimate tokens for a single content block
    fn estimate_block_tokens(block: &ContentBlock) -> usize {
        match block {
            ContentBlock::Text { text } => text.len() / 4,
            ContentBlock::Image { .. } => 1000, // Rough image token estimate
            ContentBlock::ToolUse { input, .. } => {
                // Estimate based on JSON size
                serde_json::to_string(input).map_or(100, |s| s.len() / 4)
            }
            ContentBlock::ToolResult { content, .. } => {
                // Estimate tool result size
                match content {
                    crate::models::ToolResultContent::Text(text) => text.len() / 4,
                    crate::models::ToolResultContent::Blocks(blocks) => {
                        blocks.len() * 50 // Rough estimate
                    }
                }
            }
            ContentBlock::Thinking { thinking, .. } => thinking.len() / 4,
        }
    }

    /// Classify task complexity based on request characteristics
    fn classify_complexity(req: &AnthropicRequest, tokens: usize) -> TaskComplexity {
        // Complex: long context OR multi-file OR planning hints OR many tools
        if tokens > 10000
            || Self::count_files(req) > 3
            || Self::has_planning_keywords(req)
            || req.tools.as_ref().map_or(0, |t| t.len()) > 5
        {
            return TaskComplexity::Complex;
        }

        // Simple: short, no tools, single file
        if tokens < 2000
            && req.tools.as_ref().map_or(true, |t| t.is_empty())
            && Self::count_files(req) <= 1
        {
            return TaskComplexity::Simple;
        }

        TaskComplexity::Moderate
    }

    /// Assess risk level based on tool usage and content
    fn assess_risk(req: &AnthropicRequest) -> RiskLevel {
        // High risk: shell commands or sensitive paths
        if Self::detect_shell_commands(req) || Self::detect_sensitive_paths(req) {
            return RiskLevel::High;
        }

        // Medium risk: any tools enabled
        if req.tools.as_ref().map_or(false, |t| !t.is_empty()) {
            return RiskLevel::Medium;
        }

        RiskLevel::Low
    }

    /// Count number of files referenced in message content
    fn count_files(req: &AnthropicRequest) -> usize {
        let mut count = 0;

        for msg in &req.messages {
            match &msg.content {
                MessageContent::Text(text) => {
                    // Look for file path patterns
                    count += Self::count_file_patterns(text);
                }
                MessageContent::Blocks(blocks) => {
                    for block in blocks {
                        if let ContentBlock::Text { text } = block {
                            count += Self::count_file_patterns(text);
                        }
                    }
                }
            }
        }

        count
    }

    /// Count file path patterns in text
    fn count_file_patterns(text: &str) -> usize {
        let mut count = 0;

        // Look for common file extension patterns
        let extensions = [
            ".rs", ".py", ".js", ".ts", ".jsx", ".tsx", ".go", ".java", ".cpp", ".c", ".h",
            ".md", ".txt", ".json", ".yaml", ".yml", ".toml", ".xml", ".html", ".css",
        ];

        for ext in &extensions {
            count += text.matches(ext).count();
        }

        // Deduplicate by dividing by average mentions per file
        (count / 2).max(1).min(10) // Cap at 10 files
    }

    /// Check for planning/architecture keywords
    fn has_planning_keywords(req: &AnthropicRequest) -> bool {
        let keywords = [
            "plan",
            "design",
            "architect",
            "strategy",
            "roadmap",
            "outline",
            "structure",
        ];

        // Check system prompt
        if let Some(sys) = &req.system {
            let text = match sys {
                SystemPrompt::Text(t) => t.to_lowercase(),
                SystemPrompt::Blocks(blocks) => blocks
                    .iter()
                    .map(|b| b.text.to_lowercase())
                    .collect::<Vec<_>>()
                    .join(" "),
            };

            for keyword in &keywords {
                if text.contains(keyword) {
                    return true;
                }
            }
        }

        // Check messages
        for msg in &req.messages {
            match &msg.content {
                MessageContent::Text(text) => {
                    let lower = text.to_lowercase();
                    for keyword in &keywords {
                        if lower.contains(keyword) {
                            return true;
                        }
                    }
                }
                MessageContent::Blocks(blocks) => {
                    for block in blocks {
                        if let ContentBlock::Text { text } = block {
                            let lower = text.to_lowercase();
                            for keyword in &keywords {
                                if lower.contains(keyword) {
                                    return true;
                                }
                            }
                        }
                    }
                }
            }
        }

        false
    }

    /// Detect shell command usage in tools
    fn detect_shell_commands(req: &AnthropicRequest) -> bool {
        if let Some(tools) = &req.tools {
            for tool in tools {
                if let Some(name) = &tool.name {
                    let lower = name.to_lowercase();
                    if lower.contains("bash")
                        || lower.contains("shell")
                        || lower.contains("command")
                        || lower.contains("exec")
                    {
                        return true;
                    }
                }
            }
        }

        // Also check for shell commands in tool results
        for msg in &req.messages {
            if let MessageContent::Blocks(blocks) = &msg.content {
                for block in blocks {
                    if let ContentBlock::ToolUse { name, .. } = block {
                        let lower = name.to_lowercase();
                        if lower.contains("bash")
                            || lower.contains("shell")
                            || lower.contains("command")
                        {
                            return true;
                        }
                    }
                }
            }
        }

        false
    }

    /// Detect sensitive file path access
    fn detect_sensitive_paths(req: &AnthropicRequest) -> bool {
        let sensitive_patterns = [
            "/etc/",
            "~/.ssh",
            ".env",
            "credentials",
            "secrets",
            "private_key",
            "id_rsa",
            "password",
            ".aws/credentials",
            ".config",
        ];

        // Check all text content for sensitive patterns
        for msg in &req.messages {
            match &msg.content {
                MessageContent::Text(text) => {
                    for pattern in &sensitive_patterns {
                        if text.contains(pattern) {
                            return true;
                        }
                    }
                }
                MessageContent::Blocks(blocks) => {
                    for block in blocks {
                        if let ContentBlock::Text { text } = block {
                            for pattern in &sensitive_patterns {
                                if text.contains(pattern) {
                                    return true;
                                }
                            }
                        }
                    }
                }
            }
        }

        false
    }

    /// Extract all text content from request
    fn extract_text_content(req: &AnthropicRequest) -> String {
        let mut content = String::new();

        // System prompt
        if let Some(sys) = &req.system {
            match sys {
                SystemPrompt::Text(text) => content.push_str(text),
                SystemPrompt::Blocks(blocks) => {
                    for block in blocks {
                        content.push(' ');
                        content.push_str(&block.text);
                    }
                }
            }
        }

        // Messages
        for msg in &req.messages {
            match &msg.content {
                MessageContent::Text(text) => {
                    content.push(' ');
                    content.push_str(text);
                }
                MessageContent::Blocks(blocks) => {
                    for block in blocks {
                        if let ContentBlock::Text { text } = block {
                            content.push(' ');
                            content.push_str(text);
                        }
                    }
                }
            }
        }

        content
    }

    /// Detect required capabilities from request
    fn detect_capabilities(req: &AnthropicRequest, token_estimate: usize) -> Vec<TaskCapability> {
        let mut caps = Vec::new();
        let content_text = Self::extract_text_content(req);

        // Code capability detection
        if Self::has_code_capability(&content_text, req) {
            caps.push(TaskCapability::Code);
        }

        // Design capability detection
        if Self::has_design_capability(&content_text, req) {
            caps.push(TaskCapability::Design);
        }

        // Long context detection
        if token_estimate > 100_000 {
            caps.push(TaskCapability::LongContext);
        }

        // Reasoning capability detection
        if Self::has_reasoning_capability(&content_text, req) {
            caps.push(TaskCapability::Reasoning);
        }

        // Translation capability detection
        if Self::has_translation_capability(&content_text) {
            caps.push(TaskCapability::Translation);
        }

        // Writing capability detection
        if Self::has_writing_capability(&content_text) {
            caps.push(TaskCapability::Writing);
        }

        // Data analysis capability detection
        if Self::has_data_analysis_capability(&content_text, req) {
            caps.push(TaskCapability::DataAnalysis);
        }

        // If no specific capabilities detected, default to Code
        if caps.is_empty() {
            caps.push(TaskCapability::Code);
        }

        caps
    }

    /// Detect code capability
    fn has_code_capability(text: &str, _req: &AnthropicRequest) -> bool {
        let code_keywords = [
            "code", "function", "class", "method", "refactor", "debug",
            "implement", "bug", "error", "fix", "algorithm", "optimize",
            "test", "unittest", "integration", "api", "endpoint",
            "variable", "const", "let", "import", "export", "return",
        ];

        let text_lower = text.to_lowercase();
        let has_keywords = code_keywords.iter().any(|kw| text_lower.contains(kw));

        // Check for code-related file patterns
        let has_code_files = text.contains(".js")
            || text.contains(".ts")
            || text.contains(".py")
            || text.contains(".rs")
            || text.contains(".go")
            || text.contains(".java")
            || text.contains(".cpp")
            || text.contains(".c");

        // Check for code blocks in messages
        let has_code_blocks = text.contains("```") || text.contains("``");

        has_keywords || has_code_files || has_code_blocks
    }

    /// Detect design capability
    fn has_design_capability(text: &str, req: &AnthropicRequest) -> bool {
        let design_keywords = [
            "design", "ui", "ux", "interface", "visual", "layout",
            "component", "button", "form", "color", "style", "css",
            "responsive", "mobile", "desktop", "wireframe", "mockup",
            "image", "graphic", "icon", "logo", "brand", "theme",
            "accessibility", "a11y", "usability", "user experience",
        ];

        let text_lower = text.to_lowercase();
        let has_keywords = design_keywords
            .iter()
            .filter(|kw| text_lower.contains(*kw))
            .count()
            >= 2; // Require at least 2 design keywords

        // Check for image attachments or references
        let has_images = text.contains(".png")
            || text.contains(".jpg")
            || text.contains(".svg")
            || text.contains(".gif")
            || text.contains("image/");

        // Check for design-related tools
        let has_design_tools = if let Some(ref tools) = req.tools {
            tools.iter().any(|tool| {
                tool.name
                    .as_ref()
                    .map(|n| n.contains("image") || n.contains("design"))
                    .unwrap_or(false)
            })
        } else {
            false
        };

        has_keywords || has_images || has_design_tools
    }

    /// Detect reasoning capability
    fn has_reasoning_capability(text: &str, req: &AnthropicRequest) -> bool {
        // Explicit thinking mode enabled
        if req
            .thinking
            .as_ref()
            .map(|t| t.r#type == "enabled")
            .unwrap_or(false)
        {
            return true;
        }

        let reasoning_keywords = [
            "plan", "design", "architect", "strategy", "approach",
            "analyze", "evaluate", "compare", "consider", "decide",
            "reasoning", "logic", "think", "solve", "problem",
            "complex", "system", "architecture", "tradeoff", "optimize",
        ];

        let text_lower = text.to_lowercase();
        reasoning_keywords
            .iter()
            .filter(|kw| text_lower.contains(*kw))
            .count()
            >= 3 // Require multiple reasoning indicators
    }

    /// Detect translation capability
    fn has_translation_capability(text: &str) -> bool {
        let translation_keywords = [
            "translate",
            "translation",
            "localize",
            "localization",
            "language",
            "multilingual",
            "i18n",
            "l10n",
        ];

        let language_codes = [
            "en-", "es-", "fr-", "de-", "ja-", "zh-", "ko-", "pt-", "it-", "ru-", "ar-", "hi-",
        ];

        let text_lower = text.to_lowercase();

        let has_keywords = translation_keywords
            .iter()
            .any(|kw| text_lower.contains(kw));

        let has_lang_codes = language_codes
            .iter()
            .filter(|code| text_lower.contains(*code))
            .count()
            >= 2; // Multiple language codes suggest translation

        has_keywords || has_lang_codes
    }

    /// Detect writing capability
    fn has_writing_capability(text: &str) -> bool {
        let writing_keywords = [
            "write",
            "essay",
            "article",
            "blog",
            "post",
            "content",
            "document",
            "documentation",
            "guide",
            "tutorial",
            "manual",
            "readme",
            "changelog",
            "release notes",
            "commit message",
            "creative",
            "story",
            "narrative",
            "draft",
            "edit",
            "proofread",
        ];

        let text_lower = text.to_lowercase();
        writing_keywords
            .iter()
            .filter(|kw| text_lower.contains(*kw))
            .count()
            >= 2 // Require multiple writing indicators
    }

    /// Detect data analysis capability
    fn has_data_analysis_capability(text: &str, req: &AnthropicRequest) -> bool {
        let data_keywords = [
            "analyze",
            "analysis",
            "data",
            "dataset",
            "statistics",
            "chart",
            "graph",
            "plot",
            "visualize",
            "visualization",
            "metrics",
            "report",
            "dashboard",
            "insight",
            "trend",
            "correlation",
            "regression",
            "cluster",
            "classification",
            "pandas",
            "numpy",
            "matplotlib",
            "sql",
            "query",
        ];

        let text_lower = text.to_lowercase();
        let has_keywords = data_keywords
            .iter()
            .filter(|kw| text_lower.contains(*kw))
            .count()
            >= 2;

        // Check for data-related tools (VTT, TSS in future)
        let has_data_tools = if let Some(ref tools) = req.tools {
            tools.iter().any(|tool| {
                tool.name
                    .as_ref()
                    .map(|n| {
                        n.contains("data")
                            || n.contains("analyze")
                            || n.contains("vtt")
                            || n.contains("tss")
                    })
                    .unwrap_or(false)
            })
        } else {
            false
        };

        has_keywords || has_data_tools
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::Tool;

    fn make_simple_request() -> AnthropicRequest {
        AnthropicRequest {
            model: "claude-3.5-sonnet".to_string(),
            messages: vec![crate::models::Message {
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

    #[test]
    fn test_simple_complexity() {
        let req = make_simple_request();
        let ctx = RequestContext::from_request(req);

        assert_eq!(ctx.task_complexity, TaskComplexity::Simple);
        assert_eq!(ctx.risk_level, RiskLevel::Low);
        assert!(!ctx.has_tools);
        assert!(!ctx.has_thinking);
    }

    #[test]
    fn test_token_estimation() {
        let mut req = make_simple_request();
        req.messages[0].content = MessageContent::Text("a".repeat(4000));

        let ctx = RequestContext::from_request(req);
        assert!(ctx.token_estimate >= 900 && ctx.token_estimate <= 1100);
    }

    #[test]
    fn test_shell_command_detection() {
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
        let mut req = make_simple_request();
        req.messages[0].content =
            MessageContent::Text("Read the file at ~/.ssh/id_rsa".to_string());

        let ctx = RequestContext::from_request(req);
        assert_eq!(ctx.risk_level, RiskLevel::High);
        assert!(ctx.touching_sensitive_paths);
    }

    #[test]
    fn test_code_capability_detection() {
        let mut req = make_simple_request();
        req.messages[0].content =
            MessageContent::Text("Refactor this JavaScript function to use async/await".to_string());

        let ctx = RequestContext::from_request(req);
        assert!(ctx.capabilities.contains(&TaskCapability::Code));
    }

    #[test]
    fn test_design_capability_detection() {
        let mut req = make_simple_request();
        req.messages[0].content = MessageContent::Text(
            "Create a modern UI component with responsive design and accessibility features"
                .to_string(),
        );

        let ctx = RequestContext::from_request(req);
        assert!(ctx.capabilities.contains(&TaskCapability::Design));
    }

    #[test]
    fn test_long_context_capability() {
        let mut req = make_simple_request();
        req.messages[0].content = MessageContent::Text("x".repeat(500_000));

        let ctx = RequestContext::from_request(req);
        assert!(ctx.capabilities.contains(&TaskCapability::LongContext));
    }

    #[test]
    fn test_reasoning_capability_detection() {
        let mut req = make_simple_request();
        req.messages[0].content = MessageContent::Text(
            "Analyze the architecture and design a scalable solution considering tradeoffs"
                .to_string(),
        );

        let ctx = RequestContext::from_request(req);
        assert!(ctx.capabilities.contains(&TaskCapability::Reasoning));
    }

    #[test]
    fn test_translation_capability_detection() {
        let mut req = make_simple_request();
        req.messages[0].content = MessageContent::Text(
            "Translate this documentation from en-US to ja-JP and zh-CN".to_string(),
        );

        let ctx = RequestContext::from_request(req);
        assert!(ctx.capabilities.contains(&TaskCapability::Translation));
    }

    #[test]
    fn test_writing_capability_detection() {
        let mut req = make_simple_request();
        req.messages[0].content = MessageContent::Text(
            "Write a comprehensive tutorial article about async programming".to_string(),
        );

        let ctx = RequestContext::from_request(req);
        assert!(ctx.capabilities.contains(&TaskCapability::Writing));
    }

    #[test]
    fn test_data_analysis_capability_detection() {
        let mut req = make_simple_request();
        req.messages[0].content = MessageContent::Text(
            "Analyze this dataset and create visualizations showing trends and correlations"
                .to_string(),
        );

        let ctx = RequestContext::from_request(req);
        assert!(ctx.capabilities.contains(&TaskCapability::DataAnalysis));
    }
}
