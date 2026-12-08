use std::{
    ffi::OsString,
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};

use anyhow::{Context, Result, ensure};
use reqwest::Url;
use tokio::{io::AsyncReadExt, process::Command, time::timeout};

const CONVERSION_TIMEOUT: Duration = Duration::from_secs(120);

pub async fn convert(docx: &Path) -> Result<PathBuf> {
    let docx = tokio::fs::canonicalize(docx)
        .await
        .context("resolve DOCX path")?;
    let target = docx.with_extension("pdf");
    let parent = docx.parent().context("DOCX has no parent directory")?;
    let scratch = tempfile::Builder::new()
        .prefix("lo_")
        .tempdir_in(parent)
        .context("create LibreOffice directory")?;
    let profile = Url::from_directory_path(scratch.path().join("profile"))
        .map_err(|()| anyhow::anyhow!("invalid LibreOffice profile path"))?;

    let executable = std::env::var_os("SOFFICE").unwrap_or_else(|| OsString::from("soffice"));
    let mut command = Command::new(executable);
    command
        .arg(format!("-env:UserInstallation={profile}"))
        .args(["--headless", "--convert-to", "pdf", "--outdir"])
        .arg(scratch.path())
        .arg(docx)
        .env_remove("BOT_TOKEN")
        .env_remove("TELOXIDE_TOKEN")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true);

    #[cfg(unix)]
    command.process_group(0);

    let mut child = command.spawn().context("start LibreOffice")?;
    let result = timeout(CONVERSION_TIMEOUT, child.wait()).await;
    let status = match result {
        Ok(status) => status.context("wait for LibreOffice")?,
        Err(_) => {
            #[cfg(unix)]
            if let Some(pid) = child.id() {
                use nix::{
                    sys::signal::{Signal, killpg},
                    unistd::Pid,
                };
                let _ = killpg(Pid::from_raw(pid as i32), Signal::SIGKILL);
            }

            let _ = child.kill().await;
            anyhow::bail!("LibreOffice conversion timed out");
        }
    };
    ensure!(status.success(), "LibreOffice exited with {status}");

    let output = scratch
        .path()
        .join(target.file_name().context("PDF has no filename")?);
    let mut file = tokio::fs::File::open(&output)
        .await
        .context("LibreOffice did not produce a PDF")?;
    let mut signature = [0; 5];
    file.read_exact(&mut signature)
        .await
        .context("LibreOffice produced an incomplete PDF")?;
    ensure!(&signature == b"%PDF-", "LibreOffice output is not a PDF");
    drop(file);
    tokio::fs::rename(output, &target)
        .await
        .context("move rendered PDF into place")?;
    Ok(target)
}
