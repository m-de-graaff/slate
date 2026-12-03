//! The outside programs downloads need: where they are, and how to start them unseen.

use std::path::{Path, PathBuf};
use std::process::Command;

use serde::Serialize;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Tools {
    pub ffmpeg: Option<PathBuf>,
    pub ffprobe: Option<PathBuf>,
    pub ytdlp: Option<PathBuf>,
}

/// What the settings view shows.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ToolsStatus {
    pub ffmpeg: bool,
    pub ytdlp: bool,
    /// The folder the app looks in first.
    pub folder: String,
}

fn first_existing(dirs: &[PathBuf], names: &[&str]) -> Option<PathBuf> {
    dirs.iter()
        .flat_map(|dir| names.iter().map(move |name| dir.join(name)))
        .find(|path| path.is_file())
}

/// Looks in `dirs`, in order.
pub fn find_in(dirs: &[PathBuf]) -> Tools {
    // A debug build also accepts a script named yt-dlp: the self-test's stand-in.
    let ytdlp: &[&str] = if cfg!(debug_assertions) { &["yt-dlp.exe", "yt-dlp.cmd"] } else { &["yt-dlp.exe"] };
    Tools {
        ffmpeg: first_existing(dirs, &["ffmpeg.exe"]),
        ffprobe: first_existing(dirs, &["ffprobe.exe"]),
        ytdlp: first_existing(dirs, ytdlp),
    }
}

/// Looks in the app's own tools folder, then in every folder on `PATH`.
pub fn find(tools_dir: &Path) -> Tools {
    let mut dirs = vec![tools_dir.to_path_buf()];
    if let Some(path) = std::env::var_os("PATH") {
        dirs.extend(std::env::split_paths(&path).filter(|dir| dir.is_absolute()));
    }
    find_in(&dirs)
}

pub fn status(tools_dir: &Path) -> ToolsStatus {
    let tools = find(tools_dir);
    ToolsStatus {
        ffmpeg: tools.ffmpeg.is_some() && tools.ffprobe.is_some(),
        ytdlp: tools.ytdlp.is_some(),
        folder: tools_dir.display().to_string(),
    }
}

/// A command for `program` that opens no console window and inherits no proxy settings but
/// the app's own.
pub fn command(program: &Path, proxy_url: &str) -> Command {
    let mut command = Command::new(program);
    for name in ["http_proxy", "https_proxy", "HTTP_PROXY", "HTTPS_PROXY", "all_proxy", "ALL_PROXY"] {
        command.env(name, proxy_url);
    }
    command.env_remove("no_proxy").env_remove("NO_PROXY");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_folder_that_has_a_tool_wins() {
        let dir = tempfile::tempdir().unwrap();
        let (a, b) = (dir.path().join("a"), dir.path().join("b"));
        std::fs::create_dir_all(&a).unwrap();
        std::fs::create_dir_all(&b).unwrap();
        std::fs::write(b.join("ffmpeg.exe"), b"").unwrap();
        std::fs::write(b.join("ffprobe.exe"), b"").unwrap();
        std::fs::write(a.join("ffprobe.exe"), b"").unwrap();
        std::fs::create_dir_all(a.join("yt-dlp.exe")).unwrap();
        let tools = find_in(&[a.clone(), b.clone()]);
        assert_eq!(tools.ffmpeg, Some(b.join("ffmpeg.exe")));
        assert_eq!(tools.ffprobe, Some(a.join("ffprobe.exe")));
        // A folder of that name is not the program.
        assert_eq!(tools.ytdlp, None);
        assert_eq!(find_in(&[]), Tools::default());
    }
}
