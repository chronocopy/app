//! Ctrl-C: the first one stops cleanly after the current file, the second one exits at once.

use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

use anyhow::{Result, bail};

use crate::domain::failure::{Code, Failure};

#[derive(Debug, Clone, Default)]
pub struct Interrupt(Arc<AtomicBool>);

impl Interrupt {
    pub fn install() -> Result<Self> {
        let interrupt = Self::default();
        let flag = interrupt.0.clone();
        ctrlc::set_handler(move || {
            if flag.swap(true, Ordering::SeqCst) {
                std::process::exit(130);
            }
        })?;
        Ok(interrupt)
    }

    pub fn check(&self) -> Result<()> {
        if self.0.load(Ordering::SeqCst) {
            bail!(Failure::new(
                Code::Interrupted,
                "stopped by Ctrl-C, no snapshot was written",
                "Run the command again."
            ));
        }
        Ok(())
    }
}
