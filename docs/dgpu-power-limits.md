# The dGPU power limit

The SMC limits a discrete GPU in watts. A step is one rung of the power table the GPU driver
keeps, not a fixed amount, so the same step means a different wattage on every card. macOS
asks AGPM for a power state index, Linux writes a cap to the AMD driver.

Everything here is about a T2 Mac with an AMD card bound to `amdgpu`. Where the byte is 0 the
SMC is not limiting the dGPU and there is nothing to do.

## Where the step comes from

| Place                      | What                                                     |
| -------------------------- | -------------------------------------------------------- |
| `plimit`, the second field | the dGPU step, bits 0 to 6, bit 7 is the hard limit flag |
| `MSTi`                     | the same step as a key, `ui8`, on pre-T2 machines only   |

No T2 machine has `MSTi`, so the record in the I/O window is where the step is, and on a hybrid
machine the zone keys follow the discrete GPU (`PZ2x`), see [macsmc](macsmc.md). `powermetrics`
on a Mac calls the same step `GPU2 Plimit (Ext1)`.

The step runs from 0, which is no limit, to 15, which is the deepest rung there is.

## The ladder is 16 rungs

macOS fills the power table of every Mac dGPU with 16 entries, index 0 to 15, and `HE0N` holds
16 on every machine that has it. The count goes to `HE2N` where the machine has that key and
the dGPU takes the other slot otherwise, see [step counts](step-counts.md).

Unlike the iGPU count, this one is not measured. It is a constant.

## What a step is worth

The table runs from the TDP of the card down to a floor, evenly:

```
tdp   = power1_cap_default of the amdgpu hwmon device
floor = tdp * floor_percent, rounded up
cap   = floor + (tdp - floor) * (15 - step) / 15
```

The floor is what the macOS driver of that card allows. It comes from the PCI device id:

| Card                                              | macOS driver                | Floor            |
| ------------------------------------------------- | --------------------------- | ---------------- |
| Navi 1x, `0x7310` to `0x73ff`                     | `AMDRadeonX6000Framebuffer` | 40 % of the TDP  |
| Polaris, `0x67c0` to `0x67ff`, `0x6980` to `0x699f` | `AMD9500Controller`         | 0 W              |

A card that is not in that table is left alone entirely: no cap is written and no count is
reported, because guessing a floor would mean guessing a limit nobody has read.

For a card with a 100 W TDP and a 40 % floor the ladder is:

| Step | Cap    |
| ---- | ------ |
| 0    | 100 W  |
| 1    | 96 W   |
| 8    | 68 W   |
| 15   | 40 W   |

A step can be deeper than the ladder. The SMC asks for what it wants, so clamp the step before
turning it into a watt.

## Writing the cap

```
/sys/class/drm/cardN/device/hwmon/hwmonM/name                amdgpu
/sys/class/drm/cardN/device/hwmon/hwmonM/device/device       the PCI device id
/sys/class/drm/cardN/device/hwmon/hwmonM/power1_cap          the cap, microW, writable
/sys/class/drm/cardN/device/hwmon/hwmonM/power1_cap_default  the TDP, microW
/sys/class/drm/cardN/device/hwmon/hwmonM/power1_cap_min      what the driver accepts, microW
/sys/class/drm/cardN/device/hwmon/hwmonM/power1_cap_max      what the driver accepts, microW
```

Find the card by the `hwmon` name, which is the driver name, and not by the card number: on a
hybrid machine the discrete GPU is not card0, and card0 is the iGPU.

- Everything is in micro watts, and the driver throws the last six digits away: it divides the
  value you wrote by 1e6 and works in whole watts.
- A cap the driver does not like is rejected, so clamp to what it reports in
  `power1_cap_min` and `power1_cap_max`. That matters most for a Polaris card, whose ladder
  ends at 0 W and whose driver accepts no such thing.
- A cap of the TDP is no cap. That is what gets written when the step goes back to 0 and when
  the daemon exits.

## A sleeping card is left alone

`amdgpu` puts a dGPU it is not using into runtime suspend, and it guards its sysfs files
against it:

- A read of a power file only answers while the card runs. A suspended card gives `EPERM` on
  newer kernels and an empty line on older ones, so the ladder can only be read when the card
  is awake.
- A write to `power1_cap` resumes the card, and a daemon has no business waking a card the
  machine is not using. Reads of the power files do not wake it.

Check `device/power/runtime_status` of the card and apply the cap only when it says `active`.
That leaves a dGPU that wakes between two step changes running uncapped until the step moves
again. The cap is also not in driver memory any more after a driver reload: amdgpu starts from
its power table again.

## Telling the SMC the count

Report 16 as soon as a card is found, before the first cap, through `HE2N` where the machine
has it and `HE0N` otherwise. This is what lets the SMC balance the heatpipe on the dGPU at all;
without it the SMC throttles the CPU alone, see [step counts](step-counts.md).

The card is found without touching anything that needs it awake, so the count also goes in for
a dGPU that is suspended at start.

## Still unknown

- The floors of the other cards T2 Macs ship: Vega and RDNA 2 are in no dump of a macOS driver
  power table we have, and the Mac Pro and the iMac Pro are Vega machines.
- Whether the 20 that MacPro7,1 holds in `HE2N` means that machine's ladder is 20 rungs deep.
- Whether the dGPU byte keeps a per GPU index on a machine with two of them, which is what the
  `Ext1` in the `GPU2 Plimit (Ext1)` label of `powermetrics` hints at.
- What the hard limit flag means for the dGPU byte.
- Whether the SMC expects the cap back after the card's own resume, or whether amdgpu putting
  its default back is good enough for it.

## Where this comes from

- The 16 rungs, the floor table and the linear ladder are from the
  [KaiT2en reference](reference-implementation.md), which took them from the macOS GPU drivers
  and from [t2-cruise](https://github.com/flo-coast/t2-cruise).
- The sysfs behaviour is from `amdgpu`: `amdgpu_hwmon_show_power_cap_generic` allows a read
  only through `pm_runtime_get_if_active`, `amdgpu_hwmon_set_power_cap` resumes the device with
  `pm_runtime_resume_and_get`, and both work in whole watts inside the driver.
