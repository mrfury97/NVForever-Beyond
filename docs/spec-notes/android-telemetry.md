# Android telemetry (#5128)

[documented: Linux kernel 6.16, [The /proc Filesystem](https://www.kernel.org/doc/html/v6.16/filesystems/proc.html)]
`/proc/self/status` reports resident memory in `VmRSS` as the sum of `RssAnon`, `RssFile`
and `RssShmem`. `/proc/stat` reports aggregate CPU time, with guest ticks already in user
and nice. `/proc/meminfo` reports `MemTotal` and `MemAvailable` in kB.
[documented: Android 16 QPR2, [app_neverallows.te](https://android.googlesource.com/platform/system/sepolicy/+/android16-qpr2-release/private/app_neverallows.te)]
Android can deny app access to `/proc/stat`.

[documented: POSIX.1-2024, [clock_gettime](https://pubs.opengroup.org/onlinepubs/9799919799/functions/clock_getres.html) and Android NDK r28c, `sysroot/usr/include/bits/sysconf.h`]
`CLOCK_PROCESS_CPUTIME_ID` and `CLOCK_THREAD_CPUTIME_ID` give accumulated process and
calling-thread CPU time. Bionic exposes `_SC_PHYS_PAGES` and `_SC_PAGESIZE`.

[documented: Android kernel/msm, [kgsl_pwrctrl.c at 17d718ca](https://android.googlesource.com/kernel/msm.git/+/17d718ca1528f48b1853585fef11359aa899dae1/drivers/gpu/msm/kgsl_pwrctrl.c)]
KGSL `gpubusy` publishes the busy and total times from the previous driver interval.
The driver rolls over those values periodically, so the ratio is taken within one read.
[documented: Pixel Shusky 6.1 Android 16, [pixel_gpu_sysfs.c](https://android.googlesource.com/kernel/google-modules/gpu/+/refs/heads/android-gs-shusky-6.1-android16/mali_kbase/platform/pixel/pixel_gpu_sysfs.c) and [pixel_gpu_dvfs.h](https://android.googlesource.com/kernel/google-modules/gpu/+/refs/heads/android-gs-raviole-5.10-android13/mali_kbase/platform/pixel/pixel_gpu_dvfs.h)]
The Pixel Mali driver registers `utilization` on the GPU's platform device and
prints an integer percentage.
[documented: Rockchip `develop-5.10`, [devfreq.c, `load_show`](https://github.com/rockchip-linux/kernel/blob/develop-5.10/drivers/devfreq/devfreq.c#L1808-L1840)]
Rockchip devfreq `load` prints the integer percentage and GPU clock as
`<percent>@<frequency>Hz`. GPU counters and paths vary with drivers and access policy.

[documented: Khronos, [VK_EXT_memory_budget revision 1](https://docs.vulkan.org/refpages/latest/refpages/source/VK_EXT_memory_budget.html) and [VkMemoryHeap](https://docs.vulkan.org/refpages/latest/refpages/source/VkMemoryHeap.html)]
The extension reports per-heap estimates of process usage and allocation budget, and
the base Vulkan heap properties report capacity in bytes.

[design] Android uses the same overlay sampling cadence and row gating as desktop.
The RSS fallback requires the anonymous and file components and adds the shared
component when present. Denied or invalid machine CPU data discards its previous
sample. Game cores come from the process CPU-time delta divided by elapsed wall time.
GPU probes prefer KGSL at `/sys/class/kgsl/kgsl-3d0/gpubusy`, using each driver
interval's busy/total deltas. Next they read the plain `utilization` percentage
from GPU devices in `/sys/devices/platform` or `/sys/bus/platform/devices`.
The devfreq fallback tries `load`, then `utilization` and `device/utilization`
in GPU device directories under `/sys/class/devfreq`. The load reader accepts
Rockchip's clock suffix or a plain percentage. GPU names match the `gpu` or
`mali` device name, including address prefixes and numeric instance suffixes.
The GPU row reports device-wide use bounded to 0–100%. Invalid or unreadable
counters allow fallback, and a missing reading stays unavailable.

[design] Android reports the sum of device-local Vulkan heaps, including integrated
GPUs. NVForever uses heap capacity when the extension is unavailable and leaves process
usage unknown. The overlay shows capacity alongside a dash for missing usage. The
benchmark fills `vram_used_mib` and `vram_budget_mib` only from the live driver pair.
A capacity-only reading leaves both fields empty and the benchmark schema is unchanged.
GPU estimates and capacity can inform initial cache sizing. Only a real driver budget
is saved for future allocator hints. System RAM alone drives cache pressure on Android.

[design] If system RAM availability is missing, Android still uses total RAM for cache
sizing and the system summary, falling back to Bionic's page count and page size.
The system summary uses available parallelism if sysinfo cannot report a core count.
