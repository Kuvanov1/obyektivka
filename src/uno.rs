//! Persistent LibreOffice UNO worker pool over Unix sockets.
//!
//! Configured by `OBYEKTIVKA_UNO_SOCKETS`, a comma-separated list of distinct
//! absolute Unix socket paths. When the variable is absent the bot keeps using
//! the local `pdf::convert` CLI; when it is present the pool is authoritative
//! and never falls back to the CLI.
//!
//! Wire protocol per conversion (one connection per conversion):
//! send `u32` big-endian size (1..=32 MiB) followed by the DOCX bytes, then
//! read one status byte: 0 success, 1 bad document (never retried), 2 worker
//! error (retried once). After status 0 read a `u32` big-endian size and
//! exactly that many PDF bytes (<= 32 MiB), verify the `%PDF-` signature and
//! write the sibling `.pdf` output.

use std::{
    collections::VecDeque,
    path::{Path, PathBuf},
    sync::Mutex,
    time::Duration,
};

use anyhow::{Context, Result, bail, ensure};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::UnixStream,
    sync::{Notify, Semaphore, SemaphorePermit},
};

pub const SOCKETS_ENV: &str = "OBYEKTIVKA_UNO_SOCKETS";
const MAX_BYTES: usize = 32 * 1024 * 1024;
// Whole-operation deadline: queueing for a lease, both attempts and the retry
// delay all share this budget.
const CONVERSION_DEADLINE: Duration = Duration::from_secs(120);
const RETRY_DELAY: Duration = Duration::from_millis(500);
const WORKER_START_GRACE: Duration = Duration::from_secs(5);

pub struct UnoPool {
    sockets: Vec<PathBuf>,
    available: Mutex<VecDeque<usize>>,
    slots: Semaphore,
    returned: Notify,
}

struct WorkerLease<'a> {
    pool: &'a UnoPool,
    index: usize,
    _slot: SemaphorePermit<'a>,
}

impl Drop for WorkerLease<'_> {
    fn drop(&mut self) {
        // Return the worker before the permit wakes the next waiter.
        self.pool.available.lock().unwrap().push_back(self.index);
        self.pool.returned.notify_waiters();
    }
}

enum AttemptError {
    /// Status 1: the worker rejected the document itself. Never retried.
    Document,
    /// Status 2, transport or protocol failure. Retried once.
    Transient(anyhow::Error),
}

impl UnoPool {
    /// Read the pool configuration. `Ok(None)` means the variable is unset and
    /// the caller should use the local CLI. A set-but-invalid value is an
    /// error: a configured pool must never silently fall back.
    pub fn from_env() -> Result<Option<Self>> {
        let Some(raw) = std::env::var_os(SOCKETS_ENV) else {
            return Ok(None);
        };
        let raw = raw
            .into_string()
            .map_err(|_| anyhow::anyhow!("{SOCKETS_ENV} is not valid UTF-8"))?;
        let mut paths: Vec<PathBuf> = Vec::new();
        for entry in raw.split(',') {
            let entry = entry.trim();
            ensure!(!entry.is_empty(), "{SOCKETS_ENV} contains an empty entry");
            let path = PathBuf::from(entry);
            ensure!(
                path.is_absolute(),
                "{SOCKETS_ENV} entries must be absolute socket paths"
            );
            ensure!(
                !paths.contains(&path),
                "{SOCKETS_ENV} contains a duplicate socket"
            );
            paths.push(path);
        }
        let count = paths.len();
        Ok(Some(Self {
            sockets: paths,
            available: Mutex::new((0..count).collect()),
            slots: Semaphore::new(count),
            returned: Notify::new(),
        }))
    }

    pub fn sockets(&self) -> usize {
        self.sockets.len()
    }

    /// Convert `docx` and return the sibling `.pdf` path, matching the
    /// `pdf::convert` contract.
    pub async fn convert(&self, docx: &Path) -> Result<PathBuf> {
        tokio::time::timeout(CONVERSION_DEADLINE, self.convert_inner(docx))
            .await
            .context("UNO conversion timed out")?
    }

    async fn convert_inner(&self, docx: &Path) -> Result<PathBuf> {
        let target = docx.with_extension("pdf");
        let mut avoid = None;
        for attempt in 0..2 {
            if attempt > 0 {
                tokio::time::sleep(RETRY_DELAY).await;
            }
            let worker = self.lease(avoid).await?;
            let bytes = tokio::fs::read(docx).await.context("read DOCX for UNO")?;
            ensure!(
                !bytes.is_empty() && bytes.len() <= MAX_BYTES,
                "DOCX size outside UNO protocol limits"
            );
            match self
                .exchange(worker.index, &bytes, &target, attempt > 0)
                .await
            {
                Ok(()) => return Ok(target),
                Err(AttemptError::Document) => {
                    bail!("UNO worker rejected the document");
                }
                Err(AttemptError::Transient(error)) => {
                    avoid = Some(worker.index);
                    if attempt == 0 {
                        log::warn!("UNO conversion failed ({error}); retrying");
                        continue;
                    }
                    return Err(error.context("UNO conversion failed after retry"));
                }
            }
        }
        unreachable!("conversion loop returns on the final attempt")
    }

    async fn lease(&self, avoid: Option<usize>) -> Result<WorkerLease<'_>> {
        let avoid = avoid.filter(|_| self.sockets.len() > 1);
        loop {
            let mut returned = std::pin::pin!(self.returned.notified());
            if avoid.is_some() {
                returned.as_mut().enable();
            }
            let slot = self.slots.acquire().await.context("UNO pool closed")?;
            let index = {
                let mut available = self.available.lock().unwrap();
                available
                    .iter()
                    .position(|&index| Some(index) != avoid)
                    .and_then(|position| available.remove(position))
            };
            if let Some(index) = index {
                return Ok(WorkerLease {
                    pool: self,
                    index,
                    _slot: slot,
                });
            }
            // Do not reserve the failed worker while waiting for another.
            drop(slot);
            returned.await;
        }
    }

    async fn exchange(
        &self,
        index: usize,
        docx: &[u8],
        target: &Path,
        retry: bool,
    ) -> Result<(), AttemptError> {
        let transient = |error: anyhow::Error| AttemptError::Transient(error);
        let transport = |stage: &'static str| {
            move |error: std::io::Error| {
                AttemptError::Transient(anyhow::Error::new(error).context(stage))
            }
        };

        let socket = &self.sockets[index];
        let mut stream = if retry {
            // Both workers can recycle at about the same time. Allow the
            // selected worker to bind its socket before submitting again.
            let deadline = tokio::time::Instant::now() + WORKER_START_GRACE;
            loop {
                match UnixStream::connect(socket).await {
                    Ok(stream) => break stream,
                    Err(error)
                        if matches!(
                            error.kind(),
                            std::io::ErrorKind::NotFound | std::io::ErrorKind::ConnectionRefused
                        ) && tokio::time::Instant::now() < deadline =>
                    {
                        tokio::time::sleep_until(
                            (tokio::time::Instant::now() + RETRY_DELAY).min(deadline),
                        )
                        .await;
                    }
                    Err(error) => return Err(transport("connect UNO socket")(error)),
                }
            }
        } else {
            UnixStream::connect(socket)
                .await
                .map_err(transport("connect UNO socket"))?
        };
        stream
            .write_all(&(docx.len() as u32).to_be_bytes())
            .await
            .map_err(transport("send UNO request size"))?;
        stream
            .write_all(docx)
            .await
            .map_err(transport("send UNO request"))?;
        stream
            .flush()
            .await
            .map_err(transport("send UNO request"))?;

        let mut status = [0u8; 1];
        stream
            .read_exact(&mut status)
            .await
            .map_err(transport("read UNO status"))?;
        match status[0] {
            0 => {}
            1 => return Err(AttemptError::Document),
            2 => return Err(transient(anyhow::anyhow!("UNO worker error (status 2)"))),
            other => {
                return Err(transient(anyhow::anyhow!(
                    "invalid UNO status byte {other}"
                )));
            }
        }

        let mut size = [0u8; 4];
        stream
            .read_exact(&mut size)
            .await
            .map_err(transport("read UNO PDF size"))?;
        let size = u32::from_be_bytes(size) as usize;
        if size == 0 || size > MAX_BYTES {
            return Err(transient(anyhow::anyhow!(
                "UNO PDF size outside protocol limits"
            )));
        }
        let mut pdf = vec![0u8; size];
        stream
            .read_exact(&mut pdf)
            .await
            .map_err(transport("read UNO PDF"))?;
        if !pdf.starts_with(b"%PDF-") {
            return Err(transient(anyhow::anyhow!("UNO output is not a PDF")));
        }

        let parent = target
            .parent()
            .ok_or_else(|| transient(anyhow::anyhow!("PDF has no parent directory")))?;
        let tmp = tempfile::Builder::new()
            .prefix("uno_")
            .tempfile_in(parent)
            .map_err(|error| {
                transient(anyhow::Error::new(error).context("create PDF staging file"))
            })?;
        let (file, tmp_path) = tmp.into_parts();
        let mut file = tokio::fs::File::from_std(file);
        file.write_all(&pdf).await.map_err(transport("write PDF"))?;
        file.flush().await.map_err(transport("flush PDF"))?;
        drop(file);
        tmp_path
            .persist(target)
            .map_err(|error| transient(anyhow::Error::new(error).context("move PDF into place")))?;
        Ok(())
    }
}
