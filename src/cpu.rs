// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 André Eikmeyer <andre.eikmeyer@kait2en.org>
// Copyright (C) 2026 Atharva Tiwari <atharvatiwarilinuxdev@gmail.com>
// Copyright (C) 2026 sharpenedblade

use crate::{error::Error, plimits::power_cap::PowerCap};
use glob::glob;
use nonempty::NonEmpty;
use std::{fs::File, io::Write, path::PathBuf};

const CPU_POLICY_GLOB: &str = "/sys/devices/system/cpu/cpufreq/policy*";
/// 100 MHz in KHz
const STEP_SIZE: u32 = 1000 * 100;

/// Per-device recommended minimum frequency to throttle to in KHz
fn device_cpu_floor() -> Option<u32> {
    let product_name = std::fs::read_to_string("/sys/class/dmi/id/product_name").ok()?;
    Some(
        match product_name.trim().split(',').next()? {
            "MacBookAir8" | "MacBookAir9" => 800,
            "MacBookPro15" | "MacBookPro16" => 1000,
            "iMacPro1" | "MacPro7" => 1200,
            "iMac20" => 1300,
            _ => return None,
        } * 1000,
    )
}

pub struct CpuPolicy {
    scaling_max_freq: File,
    /// minimum cpu frequency in KHz
    min_freq: u32,
    /// boost  frequency in KHz
    max_freq: u32,
    /// base frequency in KHz
    base_freq: u32,
    /// recommended cpu floor in KHz
    floor_freq: Option<u32>,
}
impl CpuPolicy {
    fn new(path: PathBuf, floor_freq: Option<u32>) -> Result<Self, Error> {
        let max_freq = std::fs::read_to_string(path.join("cpuinfo_max_freq"))
            .map_err(Error::CpuFreqLimitRead)?
            .trim()
            .parse()
            .map_err(|_| Error::CpuFreqLimitParse)?;
        let min_freq = std::fs::read_to_string(path.join("cpuinfo_min_freq"))
            .map_err(Error::CpuFreqLimitRead)?
            .trim()
            .parse()
            .map_err(|_| Error::CpuFreqLimitParse)?;
        let base_freq = std::fs::read_to_string(path.join("base_frequency"))
            .map_err(Error::CpuFreqLimitRead)?
            .trim()
            .parse()
            .map_err(|_| Error::CpuFreqLimitParse)?;
        let scaling_max_freq = std::fs::OpenOptions::new()
            .write(true)
            .open(path.join("scaling_max_freq"))
            .map_err(Error::CpuScalingLimitOpen)?;
        Ok(Self {
            scaling_max_freq,
            min_freq,
            max_freq,
            base_freq,
            floor_freq,
        })
    }
    pub fn cap_power(&mut self, plimit: PowerCap) -> Result<(), Error> {
        let target_frequency =
            (self.max_freq - (plimit.as_u8() as u32) * STEP_SIZE).max(self.min_freq);
        self.scaling_max_freq
            .write_all(target_frequency.to_string().as_bytes())
            .map_err(Error::CpuScalingLimitWrite)?;
        Ok(())
    }
    /// Number of scaling steps at or below the base frequency
    pub fn base_step_count(&self) -> u32 {
        let min_freq = self.floor_freq.unwrap_or(self.min_freq);
        (self.base_freq - min_freq) / STEP_SIZE + 1
    }
    /// Number of scaling steps above the base frequency
    pub fn boost_step_count(&self) -> u32 {
        (self.max_freq - self.base_freq) / STEP_SIZE
    }
    pub fn open_all() -> Result<NonEmpty<CpuPolicy>, Error> {
        let floor_freq = device_cpu_floor();
        let policies = glob(CPU_POLICY_GLOB)
            .unwrap()
            .filter_map(|p| p.ok())
            .map(|path| CpuPolicy::new(path, floor_freq))
            .collect::<Result<Vec<_>, Error>>()?;
        NonEmpty::collect(policies).ok_or(Error::NoCpufreqPolicies)
    }
}
