# The service

The daemon does nothing useful on its own: it has to run from boot so the limits the SMC
publishes are applied before anything loads the machine. There is one unit for it, kept in two
places.

| Place | Who uses it |
| ----- | ----------- |
| `nixosModules.macsmc-zonepower` in `flake.nix` | NixOS |
| `dist/macsmc-zonepower.service` | everything else |

Both carry the same sandbox config, and they have to be changed together: nothing checks that they
match.

## NixOS

```nix
{
  services.macsmc-zonepower.enable = true;
}
```

The package the module runs defaults to the one this flake builds, so
`services.macsmc-zonepower.package` is there when you want a different one.

## Other distros

```sh
cargo build --release
sudo install -m 755 target/release/macsmc-zonepower /usr/local/bin/
sudo install -m 644 dist/macsmc-zonepower.service /etc/systemd/system/
sudo systemctl enable --now macsmc-zonepower.service
```

`ExecStart=` in `dist/macsmc-zonepower.service` assumes the binary is in
`/usr/local/bin`.

## What the unit needs

The unit starts with the machine. A machine with nothing to read limits from has no daemon: it
exits on the missing path, and the restart limit in `[Unit]` ends the unit in `failed` rather
than letting a daemon spin. What it reads and writes once it runs:

| Path                                                       | Access      |
| ---------------------------------------------------------- | ----------- |
| `/sys/bus/platform/devices/APP0001:00/plimit`              | read        |
| `/sys/module/intel_powerclamp/parameters/max_idle`         | read        |
| `/sys/class/thermal/cooling_device*/type`                  | read        |
| `/sys/devices/system/cpu/cpufreq/policy*/cpuinfo_*`        | read        |
| `/sys/devices/system/cpu/cpufreq/policy*/base_frequency`   | read        |
| `/sys/class/dmi/id/product_name`                           | read        |
| `/sys/class/drm/card*/gt_RP0_freq_mhz`                     | read        |
| `/sys/class/drm/card*/gt_RPn_freq_mhz`                     | read        |
| `/sys/devices/system/cpu/cpufreq/policy*/scaling_max_freq` | write       |
| `/sys/class/drm/card*/gt_max_freq_mhz`                     | write       |
| `/sys/class/drm/card*/gt_boost_freq_mhz`                   | write       |
| `/sys/class/thermal/cooling_device*/cur_state`             | write       |
| `/dev/smc`                                                 | read, write |
| `/run/dbus/system_bus_socket`                              | connect     |

A machine with a discrete GPU adds the paths of the card itself, and none of them exist on any
other machine:

| Path                                                              | Access      |
| ----------------------------------------------------------------- | ----------- |
| `/sys/class/drm/card*/device/hwmon/hwmon*/name`                   | read        |
| `/sys/class/drm/card*/device/device`                              | read        |
| `/sys/class/drm/card*/device/power/runtime_status`                | read        |
| `/sys/class/drm/card*/device/hwmon/hwmon*/power1_cap_default`     | read        |
| `/sys/class/drm/card*/device/hwmon/hwmon*/power1_cap_min`         | read        |
| `/sys/class/drm/card*/device/hwmon/hwmon*/power1_cap_max`         | read        |
| `/sys/class/drm/card*/device/hwmon/hwmon*/power1_cap`             | write       |

Those attributes are mode 0644 and owned by root, and the kernel lets the owner write them
without any capability. So the daemon runs as root but with an empty
`CapabilityBoundingSet=`: it can write exactly what a root process may write, and it can do
nothing that would need a capability, no modules, no network, no mounting, no clock changes.
`User=`, `DynamicUser=` and `PrivateUsers=` are off for the same reason that keeps it root, they
would take away the ownership the writes depend on.

`/dev/smc` is a device node, not a file, so it needs a second door: the device cgroup decides
whether a process may reach a node at all. `PrivateDevices=yes` would hide every physical node
and is therefore off, and the closed `DevicePolicy=` stays on with one `DeviceAllow=` line for
`/dev/smc`, so the rest of the machine's device nodes are still unreachable. Turning off
`PrivateDevices=` does not open raw I/O either: the seccomp allow list never had the `@raw-io`
group in it, and it does not gain it here. The `ioctl` call itself is part of `@system-service`,
so the filter needs nothing for the writes.

Talking to logind is a third door. zbus, the client the daemon speaks the bus with, calls `socket`,
`connect`, `sendmsg` and `recvmsg`, and those make up the `@network-io` group, which is therefore
off the deny list. `RestrictAddressFamilies=` goes from `none` to `AF_UNIX` in the same step, so
every socket stays local whatever else the filter allows: no IP, no packet, no netlink, no vsock.
`PrivateNetwork=yes` stays on, because the bus is reached at `/run/dbus/system_bus_socket`, and a
path in the file system is not what a network namespace keeps to itself, only the abstract socket
namespace is, and the system bus does not listen there. The client also runs a thread, which is
`clone`, and `@process` is part of `@system-service` already.

`ProtectKernelTunables=` is the one hardening option that stays off, it would make all of
`/sys` read only. `ProtectSystem=strict` still makes the rest of the file system read only and
leaves `/sys` alone. Everything else is on: private `/tmp`, a closed device policy with one
node let through, one socket family and no network beyond it, other people's processes hidden
from
`/proc`, module loading blocked, personality and clock and hostname frozen, no new privileges,
no setuid or setgid files, a seccomp allow list of `@system-service` minus every group the daemon
has no use for except `@network-io`, which the bus above needs, native syscalls only, and `0077`
as the umask.

`@io-event` is the exception, it stays allowed even though the daemon runs no loop of its own. The
Rust runtime calls `poll()` before `main()` to check that file descriptors 0, 1 and 2 are
open, and aborts on an error it does not expect. Blacklisting the group makes that probe fail
with `EPERM`, and the daemon then dies at startup with an abort and a core dump without ever
reaching its own code. The bus client is the second reason it has to stay: its event loop waits on
`epoll` and `eventfd`.

The daemon exits if it cannot read or write any of those paths, and the unit restarts it. The
restart rate is capped, so a machine that never grows the paths it needs ends up with the unit
in `failed` instead of a daemon that spins.

## Stopping

`SIGTERM` and `SIGINT` stop the daemon. Before it goes it writes a zero limit to every zone, so
`systemctl stop`, `systemctl restart` or Ctrl+C leave the CPU, both GPUs and idle CPU time
uncapped instead of throttled at whatever the last limits were.

The signal only raises a flag and the daemon checks it between polls, so it stops within one
poll of the signal. Installing the handler is a `rt_sigaction` call, which is in `@signal`, and
`@system-service` already allows that group, so the filter needs nothing new.

## Suspend

The daemon runs through a suspend. The SMC forgets the counts over sleep, so they go back in when
the machine is back, see [step counts](step-counts.md).

logind is the one that starts the sleep, and it says so on the system bus: the `PrepareForSleep`
signal of `org.freedesktop.login1.Manager` carries true on the way to sleep and false on the way
back. When the daemon starts it asks logind for that signal and puts a second thread to wait on it.
The thread only raises a flag when the signal says the machine is back, and the poll takes the flag
once, so the counts are back in the SMC within 200 ms of the resume. A suspend closes nothing that
the daemon holds, and hibernation ends in a boot, where the counts go in the way they always do.

A machine that sleeps without logind learns nothing. Putting the machine to sleep by writing to
`/sys/power/state` directly goes past logind, so no signal is sent and the counts stay forgotten
until something else writes them.

The bus is opened when the daemon starts, and a machine whose bus is not up yet gets a daemon that
exits and a unit that starts it again two seconds later. A bus that goes away later ends the waiting
thread, and with it the resume handling: the daemon keeps capping and nothing says so.
