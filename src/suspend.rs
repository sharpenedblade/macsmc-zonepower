// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 sharpenedblade

use crate::error::Error;
use logind_zbus::manager::ManagerProxyBlocking;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use zbus::blocking::Connection;

pub struct Suspend(Arc<AtomicBool>);

impl Suspend {
    pub fn open() -> Result<Self, Error> {
        let connection = Connection::system().map_err(Error::Dbus)?;
        let manager = ManagerProxyBlocking::new(&connection).map_err(Error::Dbus)?;
        let signals = manager.receive_prepare_for_sleep().map_err(Error::Dbus)?;
        let flag = Arc::new(AtomicBool::new(false));
        thread::spawn({
            let flag = flag.clone();
            move || {
                for signal in signals {
                    if let Ok(args) = signal.args() {
                        flag.store(!args.start, Ordering::Relaxed);
                    }
                }
            }
        });
        Ok(Self(flag))
    }
    /// true after resume until cleared
    pub fn resumed(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }
    /// clears flag. call this after handling resume
    pub fn clear(&mut self) {
        self.0.store(false, Ordering::Relaxed);
    }
}
