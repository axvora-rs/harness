//! Model identifier checks shared by local-only Ollama adapters.

pub(crate) fn is_cloud_ollama_model(model: &str) -> bool {
    model.rsplit_once(':').is_some_and(|(_, tag)| {
        tag.eq_ignore_ascii_case("cloud")
            || tag
                .rsplit_once('-')
                .is_some_and(|(_, suffix)| suffix.eq_ignore_ascii_case("cloud"))
    })
}

#[cfg(test)]
mod tests {
    use super::is_cloud_ollama_model;

    #[test]
    fn recognizes_cloud_tags_without_rejecting_local_tags() {
        assert!(is_cloud_ollama_model("gemma4:cloud"));
        assert!(is_cloud_ollama_model("vendor/model:Cloud"));
        assert!(!is_cloud_ollama_model("gemma4:latest"));
        assert!(!is_cloud_ollama_model("gemma4:31b"));
    }
}
