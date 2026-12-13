//! Shared repository browsing and metadata for Windows folders selected on the host.

use crate::domain::valid_id;
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::{Path, PathBuf},
};

pub const MAX_REPOSITORIES: usize = 200;
pub const MAX_DEPENDENCY_DESCRIPTION_LENGTH: usize = 240;
const MAX_DIRECTORY_ENTRIES: usize = 500;
const HIDDEN_DIRECTORIES: [&str; 7] = [
    ".git",
    ".codex",
    ".aws",
    ".azure",
    ".ssh",
    "node_modules",
    "target",
];

/**
 * Saved repository metadata; removing it never removes source files.
 */
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Repository {
    /**
     * Stable identity of this saved directory.
     */
    pub id: String,
    /**
     * Display name derived from the canonical folder path.
     */
    pub name: String,
    /**
     * Canonical directory path inside the configured share.
     */
    pub path: String,
    /**
     * Creation timestamp preserved when the directory is changed.
     */
    pub created_at: String,
    /**
     * Timestamp of the last successful metadata save.
     */
    pub updated_at: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub windows: Option<WindowsRepository>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub index: Option<RepositoryIndex>,
    /**
     * Direct dependencies keyed by stable repository identity.
     */
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub depends_on: Vec<RepositoryDependency>,
}

/**
 * One directed link to another repository in the catalog.
 */
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RepositoryDependency {
    pub repository_id: String,
    pub description: String,
}

/**
 * Updates the optional description for one dependency.
 */
#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct RepositoryDependencyRequest {
    pub description: String,
}

/**
 * Atomically persists catalog entries and the user's default selection.
 */
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub struct RepositoryCatalog {
    /**
     * Registered directories without repository file contents.
     */
    pub items: Vec<Repository>,
    /**
     * Saved default repository identity, or empty for no selection.
     */
    pub selected_id: String,
}

/**
 * Adds a folder or changes its path while preserving the saved identity.
 */
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct RepositoryRequest {
    /**
     * Stable identity of this saved directory.
     */
    pub id: String,
    /**
     * Canonical directory path inside the configured share.
     */
    pub path: String,
}

/**
 * Optional Git metadata read on Windows. The container treats these paths as display data.
 */
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WindowsRepository {
    pub git_root: Option<String>,
    pub git_origin: Option<String>,
}

/**
 * Catalog input for a folder selected through the Windows repository helper.
 */
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WindowsRepositoryRequest {
    pub id: String,
    pub path: String,
    pub windows: WindowsRepository,
}

/**
 * Bounded, model-free inventory containing relative filenames only.
 */
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RepositoryIndex {
    pub indexed_at: String,
    pub files: Vec<String>,
    pub truncated: bool,
}

/**
 * Publishes an inventory only while the saved folder still has the captured revision.
 */
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RepositoryIndexRequest {
    pub expected_updated_at: String,
    pub files: Vec<String>,
    pub truncated: bool,
}

const MAX_INDEX_FILES: usize = 2000;
const MAX_INDEX_BYTES: usize = 96 * 1024;
const MAX_INDEX_PATH_BYTES: usize = 1024;

fn valid_windows_path(path: &str) -> bool {
    let bytes = path.as_bytes();
    if bytes.len() < 3 || bytes.len() > 4096 || !bytes[0].is_ascii_alphabetic() || &bytes[1..3] != b":\\" {
        return false;
    }
    let relative = &path[3..];
    relative.is_empty() || relative.split('\\').all(|part| {
        !part.is_empty()
            && !part.ends_with([' ', '.'])
            && !part.chars().any(|c| c.is_control() || "/:*?\"<>|".contains(c))
    })
}

/**
 * Builds display metadata without resolving a Windows path on the application host.
 */
pub fn windows_entry(request: WindowsRepositoryRequest) -> Result<Repository, String> {
    let WindowsRepositoryRequest { id, path, windows } = request;
    let valid_origin = windows.git_origin.as_ref().is_none_or(|origin| {
        origin.len() <= 2048
            && !origin.chars().any(|c| c.is_whitespace() || c.is_control() || "?#\\".contains(c))
            && origin.split_once("://").is_some_and(|(scheme, address)| {
                matches!(scheme, "https" | "http" | "ssh" | "git")
                    && address.split('/').next().is_some_and(|host| !host.is_empty() && !host.contains('@'))
            })
    });
    if !valid_windows_path(&path)
        || !windows.git_root.as_ref().is_none_or(|root| valid_windows_path(root))
        || !valid_origin
        || (windows.git_origin.is_some() && windows.git_root.is_none())
    {
        return Err("The Windows helper returned an invalid folder or Git origin.".into());
    }
    let name = if path.len() == 3 { path[..2].to_owned() } else {
        path.rsplit('\\').next().expect("Windows path has a final segment").to_owned()
    };
    Ok(Repository { id, name, path, windows: Some(windows), ..Repository::default() })
}

/**
 * Validates a bounded list of relative names and normalizes ordering for search.
 */
pub fn validate_index(files: &mut [String]) -> Result<(), String> {
    if files.len() > MAX_INDEX_FILES
        || files.iter().map(|file| file.len()).sum::<usize>() > MAX_INDEX_BYTES
        || files.iter().any(|file| {
            file.len() > MAX_INDEX_PATH_BYTES
                || !file.split('/').all(|component| {
                    !component.is_empty()
                        && !component.starts_with('.')
                        && !component.ends_with([' ', '.'])
                        && !component.chars().any(|c| c.is_control() || "\\:*?\"<>|".contains(c))
                })
        })
    {
        return Err("The repository inventory contains invalid paths or exceeds its limit.".into());
    }
    files.sort_unstable();
    if files.windows(2).any(|pair| pair[0] == pair[1]) {
        return Err("The repository inventory contains duplicate paths.".into());
    }
    Ok(())
}

/**
 * Restricts the folder picker to one shared root and its direct children.
 */
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BrowseResult {
    /**
     * Whether the application has an explicit repository share.
     */
    pub configured: bool,
    /**
     * Whether the configured directory can currently be browsed.
     */
    pub available: bool,
    /**
     * Canonical folder currently displayed by the picker.
     */
    pub current_path: String,
    /**
     * Parent directory when it remains inside the shared root.
     */
    pub parent_path: Option<String>,
    /**
     * Bounded list of allowed child directories.
     */
    pub directories: Vec<Directory>,
    /**
     * Whether more directories exist than the picker limit.
     */
    pub truncated: bool,
    /**
     * Actionable explanation when sharing is unavailable.
     */
    pub message: String,
}

/**
 * Exposes folder names and paths without reading file contents.
 */
#[derive(Clone, Debug, Serialize)]
pub struct Directory {
    /**
     * Display name derived from the canonical folder path.
     */
    pub name: String,
    /**
     * Canonical directory path inside the configured share.
     */
    pub path: String,
}

/**
 * Canonicalizes both boundaries so traversal and symlinks cannot escape sharing.
 */
pub fn resolve(root: Option<&Path>, requested: &str) -> Result<PathBuf, String> {
    let root = root.ok_or("Configure a repository folder to share with this app first.")?;
    let root = fs::canonicalize(root).map_err(|_| "The configured repository folder is unavailable. Check the Docker folder sharing or native path.")?;
    let path = Path::new(requested.trim());
    if !path.is_absolute() {
        return Err("Choose an existing absolute repository folder.".into());
    }
    let path =
        fs::canonicalize(path).map_err(|_| "Choose an existing absolute repository folder.")?;
    if !path.is_dir()
        || !path.starts_with(&root)
        || path.strip_prefix(&root).is_ok_and(|relative| {
            relative.components().any(|part| {
                HIDDEN_DIRECTORIES.iter().any(|hidden| {
                    part.as_os_str()
                        .to_string_lossy()
                        .eq_ignore_ascii_case(hidden)
                })
            })
        })
    {
        return Err("Choose a folder inside the configured repository root.".into());
    }
    Ok(path)
}

/**
 * Lists only directories inside the configured share and bounds large listings.
 */
pub fn browse(root: Option<&Path>, requested: &str) -> Result<BrowseResult, String> {
    let Some(configured) = root else {
        return Ok(BrowseResult { configured: false, available: false, current_path: String::new(), parent_path: None, directories: vec![], truncated: false, message: "No repository folder is shared. Configure folder sharing to browse and add repositories.".into() });
    };
    let actual = match fs::canonicalize(configured) {
        Ok(path) if path.is_dir() => path,
        _ => {
            return Ok(BrowseResult {
                configured: true,
                available: false,
                current_path: String::new(),
                parent_path: None,
                directories: vec![],
                truncated: false,
                message: "The configured repository folder is unavailable. Check folder sharing."
                    .into(),
            });
        }
    };
    let path = if requested.is_empty() {
        actual.clone()
    } else {
        resolve(Some(&actual), requested)?
    };
    let entries = fs::read_dir(&path).map_err(|_| "The selected folder could not be browsed.")?;
    let mut directories = Vec::new();
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if HIDDEN_DIRECTORIES
            .iter()
            .any(|hidden| name.eq_ignore_ascii_case(hidden))
        {
            continue;
        }
        if let Ok(target) = resolve(Some(&actual), &entry.path().to_string_lossy()) {
            directories.push(Directory {
                name,
                path: target.to_string_lossy().into_owned(),
            });
        }
        if directories.len() > MAX_DIRECTORY_ENTRIES {
            break;
        }
    }
    let truncated = directories.len() > MAX_DIRECTORY_ENTRIES;
    directories.truncate(MAX_DIRECTORY_ENTRIES);
    directories.sort_by_key(|entry| entry.name.to_lowercase());
    let parent_path = path
        .parent()
        .filter(|parent| parent.starts_with(&actual))
        .map(|parent| parent.to_string_lossy().into_owned());
    Ok(BrowseResult {
        configured: true,
        available: true,
        current_path: path.to_string_lossy().into_owned(),
        parent_path,
        directories,
        truncated,
        message: String::new(),
    })
}

/**
 * Validates the stable identity of a catalog entry.
 */
pub fn validate_id(id: &str) -> Result<(), String> {
    if !valid_id(id) {
        return Err("Repository identifier is invalid.".into());
    }
    Ok(())
}
