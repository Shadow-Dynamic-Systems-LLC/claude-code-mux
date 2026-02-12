use super::events::MLEvent;
use std::path::PathBuf;
use tokio::fs::OpenOptions;
use tokio::io::AsyncWriteExt;
use chrono::Utc;

/// Async ML event logger
#[derive(Clone)]
pub struct MLLogger {
    log_dir: PathBuf,
    enabled: bool,
    sampling_rate: f64,
}

impl MLLogger {
    pub fn new(log_dir: PathBuf, enabled: bool, sampling_rate: f64) -> Self {
        if enabled {
            // Create log directory if it doesn't exist
            if let Err(e) = std::fs::create_dir_all(&log_dir) {
                tracing::error!("Failed to create ML log directory: {}", e);
            }
        }
        Self {
            log_dir,
            enabled,
            sampling_rate,
        }
    }

    pub fn is_enabled(&self) -> bool {
        self.enabled
    }

    pub async fn log_event(&self, event: MLEvent) {
        if !self.enabled {
            return;
        }

        // Sample based on config
        if rand::random::<f64>() > self.sampling_rate {
            return;
        }

        let filename = match &event {
            MLEvent::RoutingDecision(_) => "routing.jsonl",
            MLEvent::RequestSuccess(_) => "success.jsonl",
            MLEvent::RequestFailure(_) => "errors.jsonl",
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

    /// Generate RFC3339 timestamp
    pub fn timestamp() -> String {
        Utc::now().to_rfc3339()
    }
}
