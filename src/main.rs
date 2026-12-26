// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 André Eikmeyer <andre.eikmeyer@kait2en.org>
// Copyright (C) 2026 Atharva Tiwari <atharvatiwarilinuxdev@gmail.com>
// Copyright (C) 2026 sharpenedblade

use crate::{
    cpu::CpuPolicy,
    dgpu::Dgpu,
    error::Error,
    idle_cpu::CpuIdle,
    igpu::Igpu,
    plimits::SmcPowerCaps,
    smc::{Smc, SmcKey},
    suspend::Suspend,
};
use nonempty::NonEmpty;
use signal_hook::consts::{SIGINT, SIGTERM};
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread::sleep,
    time::{self},
};

mod cpu;
mod dgpu;
mod error;
mod idle_cpu;
mod igpu;
mod plimits;
mod smc;
mod suspend;

fn main() {
    let cancellation_token = Arc::new(AtomicBool::new(false));
    signal_hook::flag::register(SIGINT, cancellation_token.clone()).unwrap();
    signal_hook::flag::register(SIGTERM, cancellation_token.clone()).unwrap();
    let mut cpu_policies = CpuPolicy::open_all().unwrap();
    println!("Found cpufreq policies");
    let mut idle_cpu = CpuIdle::open().unwrap();
    println!("Found idle cpu time device");
    let mut igpu = Igpu::open().unwrap();
    println!("Found igpu device");
    let mut dgpu = Dgpu::open().unwrap();
    if dgpu.is_some() {
        println!("Found dgpu device");
    }
    let mut smc = Smc::open().unwrap();
    println!("Found smc device");
    let mut suspend = Suspend::open().unwrap();
    send_steps_to_smc(&mut smc, &cpu_policies, &igpu, dgpu.as_ref()).unwrap();
    println!("Sent scaling step counts to smc");
    let mut plimits = SmcPowerCaps::read().unwrap();
    println!("Read initial SMC power limits");
    apply_plimts(
        &plimits,
        &mut cpu_policies,
        &mut igpu,
        &mut idle_cpu,
        dgpu.as_mut(),
    )
    .unwrap();
    println!("Applied initial power limits");
    while !cancellation_token.load(Ordering::Relaxed) {
        let resumed = suspend.resumed();
        if resumed {
            println!("Detected suspend/resume cycle");
            send_steps_to_smc(&mut smc, &cpu_policies, &igpu, dgpu.as_ref()).unwrap();
            suspend.clear();
        }
        let new_plimts = SmcPowerCaps::read().unwrap();
        if new_plimts != plimits || resumed {
            plimits = new_plimts;
            apply_plimts(
                &plimits,
                &mut cpu_policies,
                &mut igpu,
                &mut idle_cpu,
                dgpu.as_mut(),
            )
            .unwrap();
        }
        sleep(time::Duration::from_millis(200));
    }
    println!("Disabling power limits");
    apply_plimts(
        &SmcPowerCaps::disabled(),
        &mut cpu_policies,
        &mut igpu,
        &mut idle_cpu,
        dgpu.as_mut(),
    )
    .unwrap();
    println!("Exited");
}

fn apply_plimts(
    plimits: &SmcPowerCaps,
    cpu_policies: &mut NonEmpty<CpuPolicy>,
    igpu: &mut Igpu,
    idle: &mut CpuIdle,
    dgpu: Option<&mut Dgpu>,
) -> Result<(), Error> {
    for cpu in cpu_policies.iter_mut() {
        cpu.cap_power(plimits.cpu)?;
    }
    igpu.cap_power(plimits.igpu)?;
    idle.cap_power(plimits.idle)?;
    if let Some(dgpu) = dgpu
        && let Some(cap) = plimits.dgpu
    {
        dgpu.cap_power(cap)?;
    }
    Ok(())
}

fn send_steps_to_smc(
    smc: &mut Smc,
    cpu_policies: &NonEmpty<CpuPolicy>,
    igpu: &Igpu,
    dgpu: Option<&Dgpu>,
) -> Result<(), Error> {
    let (igpu_key, dgpu_key) = if smc.exists(SmcKey::Dgpu)? {
        (SmcKey::IgpuOrDgpu, SmcKey::Dgpu)
    } else {
        (SmcKey::Igpu, SmcKey::IgpuOrDgpu)
    };
    smc.write(
        SmcKey::CpuBase,
        cpu_policies.first().base_step_count().clamp(1, 127) as u8,
    )?;
    smc.write(
        SmcKey::CpuBoost,
        cpu_policies.first().boost_step_count().clamp(1, 127) as u8,
    )?;
    smc.write(igpu_key, igpu.step_count().clamp(1, 127) as u8)?;
    if let Some(dgpu) = dgpu {
        smc.write(dgpu_key, dgpu.step_count().clamp(1, 127) as u8)?;
    }
    Ok(())
}
