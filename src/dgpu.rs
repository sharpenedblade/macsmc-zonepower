// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 André Eikmeyer <andre.eikmeyer@kait2en.org>
// Copyright (C) 2026 Atharva Tiwari <atharvatiwarilinuxdev@gmail.com>
// Copyright (C) 2026 sharpenedblade

use crate::{error::Error, plimits::power_cap::PowerCap};
use std::{
    fs::File,
    io::{Read, Seek, Write},
};

pub struct Dgpu {
    /// runtime state of the card, to leave a suspended one alone
    runtime_status: File,
    /// TDP of the card
    tdp: u32,
    /// minimum power cap
    min: u32,
    /// maximum power cap
    max: u32,
    /// read the current power cap
    power_cap: File,
    /// minimum % of tdp to scale to
    floor: f32,
}

impl Dgpu {
    pub fn open() -> Result<Option<Self>, Error> {
        fn read_limit(path: &std::path::Path) -> Result<u32, Error> {
            std::fs::read_to_string(path)
                .map_err(Error::DgpuOpen)?
                .trim()
                .parse()
                .map_err(|_| Error::DgpuLimitParse)
        }
        for hwmon in glob::glob("/sys/class/drm/card*/device/hwmon/hwmon*").unwrap() {
            let hwmon_path = hwmon.unwrap();
            let hwmon_name =
                std::fs::read_to_string(hwmon_path.join("name")).map_err(Error::HwmonScan)?;
            if hwmon_name != "amdgpu" {
                continue;
            }
            // floor of the ladder in percent of the TDP, per the macOS driver of the card
            let id = std::fs::read_to_string(hwmon_path.join("device/device"))
                .map_err(Error::HwmonScan)
                .map(|id| u16::from_str_radix(id.trim().trim_start_matches("0x"), 16).ok())?;
            let floor = match id {
                // Navi 1x, AMDRadeonX6000Framebuffer
                Some(0x7310..=0x73ff) => 0.40,
                // Polaris, AMD9500Controller
                Some(0x67c0..=0x67ff | 0x6980..=0x699f) => 0.0,
                _ => return Err(Error::DgpuUnsupported),
            };
            return Ok(Some(Self {
                runtime_status: File::open(hwmon_path.join("device/power/runtime_status"))
                    .map_err(Error::DgpuOpen)?,
                tdp: read_limit(&hwmon_path.join("power1_cap_default"))?,
                min: read_limit(&hwmon_path.join("power1_cap_min"))?,
                max: read_limit(&hwmon_path.join("power1_cap_max"))?,
                power_cap: std::fs::OpenOptions::new()
                    .write(true)
                    .open(hwmon_path.join("power1_cap"))
                    .map_err(Error::DgpuOpen)?,
                floor,
            }));
        }
        Ok(None)
    }
    pub fn cap_power(&mut self, plimit: PowerCap) -> Result<(), Error> {
        // writing the cap wakes the card, so a runtime suspended one is left alone
        if self.is_suspended() {
            return Ok(());
        }
        let floor = (self.tdp as f32 * self.floor) as u32;
        let cap = (floor
            + (self.tdp - floor) * (Self::HIGHEST_STEP - plimit.as_u8() as u32)
                / Self::HIGHEST_STEP)
            .clamp(self.min, self.max);
        self.power_cap
            .write_all(cap.to_string().as_bytes())
            .map_err(Error::DgpuCapWrite)
    }
    fn is_suspended(&mut self) -> bool {
        let mut status = String::new();
        self.runtime_status
            .rewind()
            .and_then(|_| self.runtime_status.read_to_string(&mut status))
            .map(|_| status.trim() != "active")
            .unwrap_or(true)
    }
    const HIGHEST_STEP: u32 = 15;
    pub fn step_count(&self) -> u32 {
        Self::HIGHEST_STEP + 1
    }
}
