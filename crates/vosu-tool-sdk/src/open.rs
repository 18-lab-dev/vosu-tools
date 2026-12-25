//! Handing a file to the desktop's default application.
use std::{io, path::Path, process::Stdio, time::Duration};

use tokio::{io::AsyncReadExt as _, process::Command};

/// How long an opener may run before it counts as handed off. `gio open`
/// returns as soon as the application is launched or activated; some
/// `xdg-open` setups instead run the application in the foreground.
#[cfg_attr(target_os = "windows", allow(dead_code))]
const HANDOFF: Duration = Duration::from_secs(5);

/// Hands `path` to the desktop's default application for it (an `.osz` goes
/// to osu!lazer when lazer is the registered handler): `gio open` on Linux,
/// falling back to `xdg-open` where GLib is missing, Explorer on Windows.
///
/// On Linux an opener that exits unsuccessfully (no application registered,
/// launch failed) is an error carrying its message; one still running after
/// a few seconds is taken as handed off and reaped in the background.
pub async fn open_with_system(path: &Path) -> io::Result<()> {
    // Explorer exits 1 even after opening a file, so its status says nothing:
    // a started Explorer is the most Windows reports.
    #[cfg(target_os = "windows")]
    {
        let mut command = Command::new("explorer.exe");
        command.arg(plain(&path.display().to_string()));
        command.spawn().map(drop)
    }
    // Not xdg-open first: outside GNOME/KDE it types files with `file`, which
    // calls an .osz "application/zip" and opens an archive manager. gio uses
    // the shared-mime-info globs that osu! registers `.osz` under.
    #[cfg(not(target_os = "windows"))]
    {
        let mut gio = Command::new("gio");
        gio.arg("open").arg(path);
        match run(gio, HANDOFF).await {
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                let mut xdg = Command::new("xdg-open");
                xdg.arg(path);
                run(xdg, HANDOFF).await
            }
            result => result,
        }
    }
}

/// A canonical Windows path (`\\?\C:\…`, `\\?\UNC\server\…`) in the plain
/// form; Explorer does not parse the canonical one and opens nothing.
#[cfg(any(target_os = "windows", test))]
fn plain(path: &str) -> String {
    match path.strip_prefix(r"\\?\UNC\") {
        Some(rest) => format!(r"\\{rest}"),
        None => path.strip_prefix(r"\\?\").unwrap_or(path).to_owned(),
    }
}

/// Runs an opener until it exits or `handoff` passes. Its stderr is drained
/// for the whole of its life (a launched application may inherit it), so a
/// lingering opener is never killed by a closed pipe.
#[cfg_attr(target_os = "windows", allow(dead_code))]
async fn run(mut command: Command, handoff: Duration) -> io::Result<()> {
    let program = command
        .as_std()
        .get_program()
        .to_string_lossy()
        .into_owned();
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()?;
    let mut stderr = child.stderr.take().expect("stderr is piped");
    let message = tokio::spawn(async move {
        let mut text = Vec::new();
        let _ = stderr.read_to_end(&mut text).await;
        String::from_utf8_lossy(&text).trim().to_owned()
    });
    let status = match tokio::time::timeout(handoff, child.wait()).await {
        Ok(status) => status?,
        Err(_) => {
            tokio::spawn(async move { child.wait().await });
            return Ok(());
        }
    };
    if status.success() {
        return Ok(());
    }
    // The opener exited; anything it launched would have succeeded, so its
    // stderr closes now unless a stray grandchild holds it.
    let detail = tokio::time::timeout(Duration::from_secs(1), message)
        .await
        .ok()
        .and_then(Result::ok)
        .filter(|m| !m.is_empty());
    Err(io::Error::other(match detail {
        Some(detail) => format!("{program} failed ({status}): {detail}"),
        None => format!("{program} failed ({status})"),
    }))
}

#[cfg(test)]
#[test]
fn explorer_gets_the_plain_form_of_a_canonical_path() {
    for (path, expected) in [
        (r"\\?\C:\exports\a b.osz", r"C:\exports\a b.osz"),
        (r"\\?\UNC\nas\maps\a.osz", r"\\nas\maps\a.osz"),
        (r"D:\a.osz", r"D:\a.osz"),
    ] {
        assert_eq!(plain(path), expected);
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    fn shell(script: &str) -> Command {
        let mut command = Command::new("sh");
        command.arg("-c").arg(script);
        command
    }

    #[tokio::test]
    async fn an_opener_that_fails_is_an_error_with_its_message() {
        let error = run(
            shell("echo 'no application for this file' >&2; exit 4"),
            HANDOFF,
        )
        .await
        .unwrap_err();
        let text = error.to_string();
        assert!(text.contains("no application for this file"), "{text}");
        assert!(text.contains('4'), "{text}");
        assert!(run(shell("exit 1"), HANDOFF).await.is_err());
    }

    #[tokio::test]
    async fn an_opener_that_succeeds_or_keeps_running_is_handed_off() {
        run(shell("exit 0"), HANDOFF).await.unwrap();
        // After the handoff the opener keeps writing to stderr; a closed pipe
        // would kill it before it records that both writes succeeded.
        let marker = std::env::temp_dir().join(format!("vosu-open-{}", std::process::id()));
        let _ = std::fs::remove_file(&marker);
        let started = std::time::Instant::now();
        let script = format!(
            "sleep 0.5; echo late >&2 && echo later >&2 && touch '{}'",
            marker.display()
        );
        run(shell(&script), Duration::from_millis(100))
            .await
            .unwrap();
        assert!(started.elapsed() < Duration::from_millis(400));
        tokio::time::sleep(Duration::from_secs(2)).await;
        assert!(marker.exists(), "the lingering opener died");
        std::fs::remove_file(&marker).unwrap();
    }

    #[tokio::test]
    async fn a_missing_opener_is_not_found() {
        let error = run(Command::new("vosu-no-such-opener"), HANDOFF)
            .await
            .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::NotFound);
    }
}
