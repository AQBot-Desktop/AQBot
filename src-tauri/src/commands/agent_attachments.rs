//! Agent-mode attachment handling.
//!
//! Attachments are persisted under the documents root, which the built-in
//! agent's file tools cannot reach while workspace path checks are enforced.
//! Each attachment is therefore copied into `<workspace>/attachments/` and the
//! prompt sent to the model lists the workspace-relative paths, so the agent
//! can inspect, extract (e.g. `unzip`), or read the files with its own tools.

use aqbot_core::types::{AppSettings, Attachment};
use std::fs::File;
use std::io::{BufReader, Read};
use std::path::{Path, PathBuf};

const AGENT_ATTACHMENT_DIR: &str = "attachments";
const MAX_ATTACHMENT_FILE_NAME_CHARS: usize = 120;
const MAX_DUPLICATE_NAME_ATTEMPTS: usize = 1000;

/// Where a single attachment can be found by the agent.
#[derive(Debug, Clone, PartialEq, Eq)]
struct AgentAttachmentLocation {
    display_path: String,
    mime_type: String,
    file_size: u64,
}

/// Build the prompt handed to the agent SDK: the user's text, optionally
/// followed by parsed document text, followed by the list of attached files.
pub(crate) fn build_agent_prompt_with_attachments(
    file_store: &aqbot_core::file_store::FileStore,
    prompt: &str,
    attachments: &[Attachment],
    settings: &AppSettings,
    workspace: Option<&Path>,
) -> aqbot_core::error::Result<String> {
    let prompt_with_documents = super::conversations::append_document_attachment_context(
        file_store,
        prompt,
        attachments,
        settings.document_attachment_reading_enabled,
        None,
    )?;
    let locations = stage_attachments_for_agent(file_store, attachments, workspace);
    Ok(append_attachment_listing(
        &prompt_with_documents,
        &locations,
    ))
}

fn stage_attachments_for_agent(
    file_store: &aqbot_core::file_store::FileStore,
    attachments: &[Attachment],
    workspace: Option<&Path>,
) -> Vec<AgentAttachmentLocation> {
    let mut locations = Vec::new();
    for attachment in attachments {
        if attachment.file_path.is_empty() {
            continue;
        }
        let source = match file_store.validated_path(&attachment.file_path) {
            Ok(path) if path.is_file() => path,
            Ok(path) => {
                tracing::warn!(
                    "[agent] Attachment {} is missing at {}",
                    attachment.file_name,
                    path.display()
                );
                continue;
            }
            Err(error) => {
                tracing::warn!(
                    "[agent] Invalid attachment path for {}: {error}",
                    attachment.file_name
                );
                continue;
            }
        };
        let display_path = match workspace.filter(|path| !path.as_os_str().is_empty()) {
            Some(workspace) => match copy_into_workspace(&source, workspace, &attachment.file_name)
            {
                Ok(relative) => relative,
                Err(error) => {
                    tracing::warn!(
                        "[agent] Failed to copy attachment {} into workspace: {error}",
                        attachment.file_name
                    );
                    source.display().to_string()
                }
            },
            None => source.display().to_string(),
        };
        let file_size = std::fs::metadata(&source)
            .map(|meta| meta.len())
            .unwrap_or(attachment.file_size);
        locations.push(AgentAttachmentLocation {
            display_path,
            mime_type: aqbot_core::storage_paths::normalize_attachment_mime_type(
                &attachment.file_name,
                &attachment.file_type,
            ),
            file_size,
        });
    }
    locations
}

/// Copy `source` into `<workspace>/attachments/` and return the
/// workspace-relative path (always `/`-separated). An identical file already
/// present under the same name is reused, so regenerating a reply does not
/// create duplicates.
fn copy_into_workspace(
    source: &Path,
    workspace: &Path,
    file_name: &str,
) -> std::io::Result<String> {
    let dir = workspace.join(AGENT_ATTACHMENT_DIR);
    std::fs::create_dir_all(&dir)?;
    let safe_name = sanitize_attachment_file_name(file_name);
    let (stem, extension) = split_extension(&safe_name);
    for attempt in 0..MAX_DUPLICATE_NAME_ATTEMPTS {
        let candidate_name = if attempt == 0 {
            safe_name.clone()
        } else {
            format!("{stem} ({attempt}){extension}")
        };
        let target = dir.join(&candidate_name);
        if target.exists() {
            if target.is_file() && files_have_same_content(source, &target)? {
                return Ok(format!("{AGENT_ATTACHMENT_DIR}/{candidate_name}"));
            }
            continue;
        }
        copy_atomically(source, &target)?;
        return Ok(format!("{AGENT_ATTACHMENT_DIR}/{candidate_name}"));
    }
    Err(std::io::Error::new(
        std::io::ErrorKind::AlreadyExists,
        format!("Too many attachments named {safe_name}"),
    ))
}

fn copy_atomically(source: &Path, target: &Path) -> std::io::Result<()> {
    let temp = temp_sibling(target);
    if let Err(error) = std::fs::copy(source, &temp) {
        let _ = std::fs::remove_file(&temp);
        return Err(error);
    }
    if let Err(error) = std::fs::rename(&temp, target) {
        let _ = std::fs::remove_file(&temp);
        return Err(error);
    }
    Ok(())
}

fn temp_sibling(target: &Path) -> PathBuf {
    let name = target
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    target.with_file_name(format!(".{name}.{}.partial", aqbot_core::utils::gen_id()))
}

fn files_have_same_content(left: &Path, right: &Path) -> std::io::Result<bool> {
    if std::fs::metadata(left)?.len() != std::fs::metadata(right)?.len() {
        return Ok(false);
    }
    let mut left = BufReader::new(File::open(left)?);
    let mut right = BufReader::new(File::open(right)?);
    let mut left_buf = [0u8; 64 * 1024];
    let mut right_buf = [0u8; 64 * 1024];
    loop {
        let read = left.read(&mut left_buf)?;
        if read == 0 {
            return Ok(true);
        }
        right.read_exact(&mut right_buf[..read])?;
        if left_buf[..read] != right_buf[..read] {
            return Ok(false);
        }
    }
}

/// Reduce an uploaded file name to a single, portable path component.
fn sanitize_attachment_file_name(file_name: &str) -> String {
    let base = file_name.rsplit(['/', '\\']).next().unwrap_or_default();
    let replaced: String = base
        .chars()
        .map(|ch| match ch {
            '<' | '>' | ':' | '"' | '|' | '?' | '*' => '_',
            ch if ch.is_control() => '_',
            ch => ch,
        })
        .collect();
    let trimmed = replaced
        .trim_matches(|ch: char| ch.is_whitespace() || ch == '.')
        .to_string();
    let name = if trimmed.is_empty() {
        "attachment".to_string()
    } else {
        trimmed
    };
    truncate_preserving_extension(&name, MAX_ATTACHMENT_FILE_NAME_CHARS)
}

fn split_extension(name: &str) -> (&str, &str) {
    match name.rfind('.') {
        Some(index) if index > 0 && name.len() - index <= 16 => name.split_at(index),
        _ => (name, ""),
    }
}

fn truncate_preserving_extension(name: &str, max_chars: usize) -> String {
    if name.chars().count() <= max_chars {
        return name.to_string();
    }
    let (stem, extension) = split_extension(name);
    let stem_budget = max_chars.saturating_sub(extension.chars().count()).max(1);
    let stem: String = stem.chars().take(stem_budget).collect();
    format!("{stem}{extension}")
}

fn format_file_size(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["KB", "MB", "GB", "TB"];
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    let mut value = bytes as f64 / 1024.0;
    let mut unit = UNITS[0];
    for next in UNITS.iter().skip(1) {
        if value < 1024.0 {
            break;
        }
        value /= 1024.0;
        unit = next;
    }
    format!("{value:.1} {unit}")
}

fn append_attachment_listing(prompt: &str, locations: &[AgentAttachmentLocation]) -> String {
    if locations.is_empty() {
        return prompt.to_string();
    }
    let mut result = prompt.trim_end().to_string();
    if !result.is_empty() {
        result.push_str("\n\n");
    }
    result.push_str("[Attached files]\n");
    result.push_str(
        "The user attached the following files. Use your tools to inspect, extract, or read them as needed.\n",
    );
    for location in locations {
        result.push_str(&format!(
            "- `{}` ({}, {})\n",
            location.display_path,
            location.mime_type,
            format_file_size(location.file_size)
        ));
    }
    result.trim_end().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::io::{Cursor, Write};

    struct TempDirs {
        root: PathBuf,
    }

    impl TempDirs {
        fn new() -> Self {
            let root = std::env::temp_dir().join(format!(
                "aqbot-agent-attachments-test-{}",
                aqbot_core::utils::gen_id()
            ));
            fs::create_dir_all(root.join("documents")).unwrap();
            fs::create_dir_all(root.join("workspace")).unwrap();
            Self { root }
        }

        fn file_store(&self) -> aqbot_core::file_store::FileStore {
            aqbot_core::file_store::FileStore::with_root(self.root.join("documents"))
        }

        fn workspace(&self) -> PathBuf {
            self.root.join("workspace")
        }
    }

    impl Drop for TempDirs {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    fn save_attachment(
        file_store: &aqbot_core::file_store::FileStore,
        bytes: &[u8],
        file_name: &str,
        file_type: &str,
    ) -> Attachment {
        let saved = file_store.save_file(bytes, file_name, file_type).unwrap();
        Attachment {
            id: aqbot_core::utils::gen_id(),
            file_type: file_type.into(),
            file_name: file_name.into(),
            file_path: saved.storage_path,
            file_size: bytes.len() as u64,
            data: None,
        }
    }

    fn test_docx_bytes(text: &str) -> Vec<u8> {
        let cursor = Cursor::new(Vec::new());
        let mut zip = zip::ZipWriter::new(cursor);
        let options = zip::write::SimpleFileOptions::default();
        zip.start_file("word/document.xml", options).unwrap();
        write!(
            zip,
            r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p><w:r><w:t>{}</w:t></w:r></w:p></w:body></w:document>"#,
            text
        )
        .unwrap();
        zip.finish().unwrap().into_inner()
    }

    #[test]
    fn zip_attachment_is_copied_into_workspace_and_listed() {
        let dirs = TempDirs::new();
        let file_store = dirs.file_store();
        let attachment = save_attachment(
            &file_store,
            b"PK\x03\x04zip",
            "project.zip",
            "application/zip",
        );

        let prompt = build_agent_prompt_with_attachments(
            &file_store,
            "Review this project",
            &[attachment],
            &AppSettings::default(),
            Some(&dirs.workspace()),
        )
        .unwrap();

        let staged = dirs.workspace().join("attachments").join("project.zip");
        assert_eq!(fs::read(&staged).unwrap(), b"PK\x03\x04zip");
        assert!(prompt.starts_with("Review this project\n\n[Attached files]\n"));
        assert!(prompt.contains("- `attachments/project.zip` (application/zip, 7 B)"));
    }

    #[test]
    fn regenerating_reuses_identical_staged_file() {
        let dirs = TempDirs::new();
        let file_store = dirs.file_store();
        let attachment = save_attachment(&file_store, b"same", "notes.txt", "text/plain");
        let workspace = dirs.workspace();

        for _ in 0..2 {
            let prompt = build_agent_prompt_with_attachments(
                &file_store,
                "Read",
                std::slice::from_ref(&attachment),
                &AppSettings::default(),
                Some(&workspace),
            )
            .unwrap();
            assert!(prompt.contains("`attachments/notes.txt`"));
        }

        let entries = fs::read_dir(workspace.join("attachments")).unwrap().count();
        assert_eq!(entries, 1);
    }

    #[test]
    fn different_file_with_same_name_gets_numbered_copy() {
        let dirs = TempDirs::new();
        let file_store = dirs.file_store();
        let first = save_attachment(&file_store, b"first", "data.csv", "text/csv");
        let second = save_attachment(&file_store, b"second!", "data.csv", "text/csv");

        let prompt = build_agent_prompt_with_attachments(
            &file_store,
            "Compare",
            &[first, second],
            &AppSettings::default(),
            Some(&dirs.workspace()),
        )
        .unwrap();

        let dir = dirs.workspace().join("attachments");
        assert_eq!(fs::read(dir.join("data.csv")).unwrap(), b"first");
        assert_eq!(fs::read(dir.join("data (1).csv")).unwrap(), b"second!");
        assert!(prompt.contains("`attachments/data.csv`"));
        assert!(prompt.contains("`attachments/data (1).csv`"));
    }

    #[test]
    fn missing_workspace_falls_back_to_absolute_document_path() {
        let dirs = TempDirs::new();
        let file_store = dirs.file_store();
        let attachment = save_attachment(&file_store, b"zip", "archive.zip", "application/zip");
        let source = file_store.validated_path(&attachment.file_path).unwrap();

        let prompt = build_agent_prompt_with_attachments(
            &file_store,
            "Inspect",
            &[attachment],
            &AppSettings::default(),
            None,
        )
        .unwrap();

        assert!(prompt.contains(&format!("`{}`", source.display())));
    }

    #[test]
    fn prompt_without_attachments_is_unchanged() {
        let dirs = TempDirs::new();
        let prompt = build_agent_prompt_with_attachments(
            &dirs.file_store(),
            "Just text",
            &[],
            &AppSettings::default(),
            Some(&dirs.workspace()),
        )
        .unwrap();
        assert_eq!(prompt, "Just text");
        assert!(!dirs.workspace().join("attachments").exists());
    }

    #[test]
    fn agent_prompt_obeys_document_attachment_reading_setting() {
        let dirs = TempDirs::new();
        let file_store = dirs.file_store();
        let docx = test_docx_bytes("Agent document context");
        let attachments = vec![save_attachment(
            &file_store,
            &docx,
            "agent-notes.docx",
            "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        )];
        let mut settings = AppSettings::default();

        let disabled = build_agent_prompt_with_attachments(
            &file_store,
            "Inspect this",
            &attachments,
            &settings,
            Some(&dirs.workspace()),
        )
        .unwrap();
        settings.document_attachment_reading_enabled = true;
        let enabled = build_agent_prompt_with_attachments(
            &file_store,
            "Inspect this",
            &attachments,
            &settings,
            Some(&dirs.workspace()),
        )
        .unwrap();

        assert!(!disabled.contains("Agent document context"));
        assert!(disabled.contains("`attachments/agent-notes.docx`"));
        assert!(enabled.contains("Agent document context"));
        assert!(enabled.contains("`attachments/agent-notes.docx`"));
    }

    #[test]
    fn file_names_are_reduced_to_a_safe_single_component() {
        assert_eq!(sanitize_attachment_file_name("../../etc/passwd"), "passwd");
        assert_eq!(sanitize_attachment_file_name("C:\\tmp\\a.zip"), "a.zip");
        assert_eq!(sanitize_attachment_file_name("a<b>:c?.zip"), "a_b__c_.zip");
        assert_eq!(sanitize_attachment_file_name(".."), "attachment");
        assert_eq!(sanitize_attachment_file_name("  .hidden. "), "hidden");
        assert_eq!(sanitize_attachment_file_name("报告 v2.zip"), "报告 v2.zip");
        let long = format!("{}.zip", "x".repeat(300));
        let truncated = sanitize_attachment_file_name(&long);
        assert_eq!(truncated.chars().count(), MAX_ATTACHMENT_FILE_NAME_CHARS);
        assert!(truncated.ends_with(".zip"));
    }

    #[test]
    fn file_sizes_are_human_readable() {
        assert_eq!(format_file_size(512), "512 B");
        assert_eq!(format_file_size(2048), "2.0 KB");
        assert_eq!(format_file_size(3 * 1024 * 1024 + 200 * 1024), "3.2 MB");
    }
}
