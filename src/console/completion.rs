//! Explicit, one-shot actions on a successfully deployed batch.
use super::{
    Console,
    ftp::{Ftp, ftp_path},
};
use crate::error::Error;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    #[default]
    None,
    RestartAurora,
    Reboot,
}

#[derive(Default, Serialize)]
pub struct Available {
    pub restart_aurora: bool,
    pub reboot: bool,
    pub artwork: bool,
}

impl Available {
    pub fn probe(ftp: &mut Ftp, console: &Console) -> Result<Self, Error> {
        let help = ftp.diagnostic("HELP SITE")?.unwrap_or_default();
        let advertised = |cmd: &str| {
            help.lines().any(|line| {
                let mut words = line.split_ascii_whitespace();
                words.next() == Some("Command:")
                    && words.next() == Some("SITE")
                    && words.next() == Some(cmd)
            })
        };
        let root = ftp_path(&console.aurora_path);
        let reboot = advertised("REBOOT");
        let installed = root != "/"
            && ftp
                .stat(&format!("{root}/Aurora.xex"))
                .ok()
                .flatten()
                .is_some_and(|e| !e.is_dir && e.size > 0);
        let restart_aurora =
            installed && advertised("RESTART") && ftp.diagnostic("SITE REVISION")?.is_some();
        Ok(Self {
            artwork: installed,
            restart_aurora,
            reboot,
        })
    }
    pub fn supports(&self, action: Action) -> bool {
        match action {
            Action::None => true,
            Action::RestartAurora => self.restart_aurora,
            Action::Reboot => self.reboot,
        }
    }
}

impl Action {
    pub fn eligible(
        self,
        done: usize,
        total: usize,
        changed: bool,
        refreshed: bool,
        cancelled: bool,
    ) -> bool {
        self != Self::None && total > 0 && done == total && changed && refreshed && !cancelled
    }

    pub fn request(self, console: &Console, cancelled: impl Fn() -> bool) -> Result<(), Error> {
        if self == Self::None {
            return Ok(());
        }
        let mut ftp = console.connect()?;
        if !Available::probe(&mut ftp, console)?.supports(self) || cancelled() {
            return Err(Error::validation("Action unavailable or job cancelled"));
        }
        ftp.finish_copy(self)
    }
}

/// Readiness is observed separately from the one-shot command result.
pub async fn wait_ready(
    c: &Console,
    token: tokio_util::sync::CancellationToken,
    timeout: std::time::Duration,
) -> &'static str {
    let until = tokio::time::Instant::now() + timeout;
    loop {
        tokio::select! {
            _ = token.cancelled()=>return "cancelled",
            _ = tokio::time::sleep_until(until)=>return "timeout",
            _ = tokio::time::sleep(std::time::Duration::from_secs(4))=>{}
        }
        let mut target = c.clone();
        target.transfer.connect_timeout_secs = 3;
        target.transfer.operation_timeout_secs = 4;
        target.transfer.transfer_timeout_secs = 4;
        let check = tokio::task::spawn_blocking(move || {
            let mut f = target.connect()?;
            let ready = f.list(&ftp_path(&target.aurora_path)).map(|entries| {
                entries
                    .iter()
                    .any(|e| !e.is_dir && e.name.eq_ignore_ascii_case("Aurora.xex"))
            });
            f.quit();
            ready
        });
        if matches!(
            tokio::time::timeout_at(until, check).await,
            Ok(Ok(Ok(true)))
        ) {
            return "FTP ready";
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn readiness_timeout_is_separate_from_action() {
        assert_eq!(
            wait_ready(
                &Console::default(),
                Default::default(),
                std::time::Duration::from_millis(5)
            )
            .await,
            "timeout"
        );
    }
    #[test]
    fn only_after_a_complete_changed_batch() {
        let a = Action::Reboot;
        assert!(a.eligible(3, 3, true, true, false));
        assert!(!a.eligible(2, 3, true, true, false));
        assert!(!a.eligible(3, 3, false, true, false));
        assert!(!a.eligible(3, 3, true, false, false));
        assert!(!a.eligible(3, 3, true, true, true));
        assert!(!Action::default().eligible(3, 3, true, true, false));
        assert!(serde_json::from_str::<Action>(r#""shutdown""#).is_err());
    }
}
